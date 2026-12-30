// The extension's tests inside VS Code (test/run.mjs starts it): each opens a file of the test's workspace in the viewer
// and waits for its page to tell what it shows (src/page.mjs `PROBE`). The first that fails fails the run.

const assert = require("node:assert/strict");
const fs = require("node:fs");
const { tmpdir } = require("node:os");
const path = require("node:path");
const { setTimeout } = require("node:timers/promises");
const vscode = require("vscode");

const workspace = process.env.RNL_TEST_WORKSPACE;
const file = (p) => vscode.Uri.file(path.join(workspace, p));

/** The extension's test API: what its pages tell. */
async function extensionApi() {
  const extension = vscode.extensions.getExtension("rich-netlist.rnl-viewer");
  assert.ok(extension, "the extension is there");
  const api = await extension.activate();
  assert.ok(api?.probes, "the extension runs in test mode");
  return api;
}
const probes = async () => (await extensionApi()).probes;

const drawn = (state) => state.doc !== null && state.drawn > 0 && !state.busy;

// The reference itself is chosen by the core. The rest of the draft must survive byte for byte.
function withReference(actual, draft) {
  assert.equal(actual.match(/@USE-PACKAGE\(/g)?.length, 1);
  assert.equal(actual.replace(/; @USE-PACKAGE\([^)]+\)/, ""), draft);
}

async function waitForTabDirty(uri, dirty) {
  for (let attempt = 0; attempt < 100; attempt++) {
    const tab = vscode.window.tabGroups.all.flatMap(({ tabs }) => tabs)
      .find(({ input }) => input instanceof vscode.TabInputCustom && input.uri.fsPath === uri.fsPath);
    if (tab?.isDirty === dirty) return;
    await setTimeout(50);
  }
  assert.fail(`the viewer tab did not reach isDirty=${dirty}`);
}

/**
 * The errors a page met, but the one it makes on purpose: the page's check for a browser too old for it makes a Worker of
 * a `data:` address, which the policy refuses, after the check has what it needs (index.html).
 */
const errors = (state) => state.errors.filter((e) => e !== "policy: worker-src data");

async function untilValue(read) {
  for (let attempt = 0; attempt < 150; attempt++) {
    const value = read();
    if (value) return value;
    await setTimeout(50);
  }
  assert.fail("The VS Code operation did not finish.");
}

async function siblingTab(uri, open) {
  const siblings = () => vscode.window.tabGroups.all.flatMap(({ tabs }) => tabs).map(({ input }) => input)
    .filter((input) => input instanceof vscode.TabInputCustom && input.uri.fsPath === uri.fsPath && input.uri.query);
  const existing = new Set(siblings().map(({ uri }) => uri.toString()));
  await open();
  const sibling = await untilValue(() => siblings().find(({ uri }) => !existing.has(uri.toString())));
  return sibling.uri.toString();
}

const tests = {
  async "agent commands, token links and the loopback client reach the Viewer only after opt-in"() {
    const uri = file("proj/sim/agent-view.sp");
    const top = fs.readFileSync(file("proj/sim/top.sp").fsPath, "utf8");
    const mark = "@RECTANGLE {(0, 0) (2, 2)}";
    fs.writeFileSync(uri.fsPath, top.replace(".end", [
      '* @RNL(type="comment", id="check", anchor="#R1", by="agent", text="Check R1") {',
      `*   ${mark};`,
      "* }",
      ".end",
    ].join("\n")));
    const api = await extensionApi();
    const state = (target) => vscode.commands.executeCommand("rnl.viewer.state", target);
    const run = (command, args, target) => vscode.commands.executeCommand("rnl.viewer.run", command, args, target);
    assert.equal(api.controlInfo(), null);
    assert.equal((await state()).ok, false);
    await vscode.commands.executeCommand("vscode.openWith", uri, "rnl.viewer");
    await api.probes.until(uri.fsPath, drawn);
    await vscode.commands.executeCommand("rnl.startAgentControl");
    const info = api.controlInfo();
    assert.ok(info);
    assert.deepEqual(api.controlEnvironment(), { token: info.token, address: info.address });
    const http = async (body, token = info.token) => {
      const response = await fetch(info.address, { method: "POST", headers: {
        "Content-Type": "application/json", "X-RNL-Control": token,
      }, body: JSON.stringify(body) });
      return { status: response.status, value: await response.json() };
    };
    try {
      const ready = await state(uri);
      assert.equal(ready.ok, true, JSON.stringify(ready));
      assert.equal(ready.result.minimal, false);
      assert.equal((await run("toggle-minimal", {}, uri)).ok, true);
      const held = await http({ state: true });
      assert.equal(held.status, 200);
      assert.equal(held.value.result.minimal, true);
      assert.equal((await http({ state: true }, "invalid")).status, 403);
      const list = await http({ list: true });
      assert.ok(list.value.result.some(({ id }) => id === "toggle-minimal"));
      const link = (token) => vscode.Uri.parse(`${vscode.env.uriScheme}://rich-netlist.rnl-viewer/run?token=${token}&command=toggle-minimal`);
      await assert.rejects(api.handleUri(link("invalid")), /control link was refused/);
      assert.equal((await api.handleUri(link(info.token))).ok, true);
      assert.equal((await state()).result.minimal, false);
      assert.equal((await run("load-clipboard", {}, uri)).reason, "refused");
      const svg = file("proj/sim/agent-output.svg").fsPath;
      fs.writeFileSync(svg, "existing");
      const denied = await http({ command: "export-svg", args: { path: svg } });
      assert.equal(denied.value.reason, "exists", JSON.stringify(denied.value));
      assert.equal(fs.readFileSync(svg, "utf8"), "existing");
      const saved = await http({ command: "export-svg", args: { path: svg, overwrite: true } });
      assert.equal(saved.value.ok, true, JSON.stringify(saved.value));
      assert.match(fs.readFileSync(svg, "utf8"), /<svg\b/);
    } finally {
      await vscode.commands.executeCommand("rnl.stopAgentControl");
    }
    assert.equal(api.controlInfo(), null);
    assert.deepEqual(api.controlEnvironment(), { token: undefined, address: undefined });
    await assert.rejects(http({ state: true }));
    assert.equal((await state()).ok, false);

    // A new session gives the panel client its own rate budget and invalidates the old token.
    await vscode.commands.executeCommand("rnl.startAgentControl");
    try {
      const { address, token } = api.controlInfo();
      const headers = { Authorization: `Bearer ${token}` };
      const health = address + "/health";
      assert.equal((await fetch(health, { headers: { Authorization: `Bearer ${info.token}` } })).status, 403);
      const ready = await fetch(health, { headers });
      assert.equal(ready.status, 200);
      assert.deepEqual(await ready.json(), { ok: true, ready: true });
      const head = await fetch(health, { method: "HEAD", headers });
      assert.equal(head.status, 200);
      assert.equal(await head.text(), "");

      const post = async (body) => {
        const response = await fetch(address, { method: "POST", headers: { ...headers, "Content-Type": "application/json" },
          body: JSON.stringify(body) });
        assert.equal(response.status, 200);
        const reply = await response.json();
        assert.equal(reply.ok, true, JSON.stringify(reply));
        return reply;
      };
      const before = (await post({ state: true })).result;
      assert.ok(before.file.path && before.circuit);
      const review = await post({ command: "list-comments", args: { withMarks: true, withContext: true } });
      assert.equal(review.result.total, 1);
      assert.equal(review.result.offset, 0);
      assert.match(review.result.revision?.document_sha256, /^[0-9a-f]{64}$/);
      assert.equal(review.result.comments.length, 1);
      const [comment] = review.result.comments;
      assert.equal(comment.id, "check");
      assert.ok(Array.isArray(comment.marks) && comment.marks.length > 0);
      assert.ok(comment.context?.objects.some(object => object.ref === "#R1"));
      const buildsBefore = api.probes.states.get(uri.fsPath).builds;
      const receipt = await post({ command: "reload" });
      assert.ok(!receipt.waiting && receipt.result !== false);
      await api.probes.until(uri.fsPath, s => drawn(s) && s.builds > buildsBefore);
      const after = (await post({ state: true })).result;
      assert.equal(after.file.path, before.file.path);
      assert.equal(after.circuit, before.circuit);
      assert.ok(!after.dialog);
    } finally {
      await vscode.commands.executeCommand("rnl.stopAgentControl");
    }
  },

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

  async "the standard package is a persistent reading preference and only a saved entry gets the reference"() {
    const api = await extensionApi();
    const all = api.probes;
    const source = fs.readFileSync(file("proj/sim/top.sp").fsPath, "utf8");
    const first = file("proj/sim/standard.sp");
    const next = file("proj/sim/without-standard.sp");
    const copy = file("proj/sim/standard-copy.sp");
    const part = file("proj/sim/extra.inc");
    const originalPart = fs.readFileSync(part.fsPath, "utf8");
    const open = async (uri) => {
      fs.writeFileSync(uri.fsPath, source);
      await vscode.commands.executeCommand("vscode.openWith", uri, "rnl.viewer");
      return all.until(uri.fsPath, drawn);
    };
    const change = async (uri, enabled) => {
      await all.command(uri.fsPath, "toggle-include-std");
      await all.until(uri.fsPath, (s) => drawn(s) && s.includeStd === enabled && !s.dirty);
      await waitForTabDirty(uri, false);
      assert.equal(fs.readFileSync(uri.fsPath, "utf8"), source);
    };
    const state = await open(first);
    assert.equal(state.includeStd, true);
    await waitForTabDirty(first, false);
    await api.saveAs(first, copy);
    withReference(fs.readFileSync(copy.fsPath, "utf8"), source);
    await change(first, false);
    const reopened = await open(next);
    assert.equal(reopened.includeStd, false);
    assert.equal(reopened.autoInclude, state.autoInclude);
    await api.saveAs(next, copy);
    assert.equal(fs.readFileSync(copy.fsPath, "utf8"), source);
    await change(next, true);
    assert.equal(fs.readFileSync(part.fsPath, "utf8"), originalPart);
  },

  async "native Save As and Save follow an unapplied replacement include through its children"() {
    const api = await extensionApi();
    const all = api.probes;
    const uri = file("proj/sim/draft.sp");
    const copy = file("proj/sim/draft-copy.sp");
    const original = '* top\n.include "extra.inc"\nR1 a 0 1k\n.end\n';
    const draft = original.replace("extra.inc", "branch.inc");
    const off = '* off\n* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-all") {} }\n';
    fs.writeFileSync(uri.fsPath, original);
    fs.writeFileSync(file("proj/sim/branch.inc").fsPath, '* branch\n.include "off.inc"\n');
    fs.writeFileSync(file("proj/sim/off.inc").fsPath, off);
    await vscode.commands.executeCommand("vscode.openWith", uri, "rnl.viewer");
    // The unplaced netlist has no SVG until solved.
    await all.until(uri.fsPath, (s) => s.doc?.path.endsWith("/draft.sp") && !s.busy && s.includeStd);
    await all.command(uri.fsPath, "toggle-edit");
    await all.panels.get(uri.fsPath).webview.postMessage({ rnl: 1, probe: "edit", replace: true, text: draft });
    await waitForTabDirty(uri, true);
    await api.saveAs(uri, copy);
    assert.equal(fs.readFileSync(copy.fsPath, "utf8"), draft);
    assert.equal(fs.readFileSync(uri.fsPath, "utf8"), original);
    await vscode.workspace.save(uri);
    await waitForTabDirty(uri, false);
    await all.until(uri.fsPath, (s) => !s.dirty);
    assert.equal(fs.readFileSync(uri.fsPath, "utf8"), draft);
    assert.equal(fs.readFileSync(file("proj/sim/off.inc").fsPath, "utf8"), off);
  },

  async "a dirty custom editor refuses backup without writing a file, and Save All works in the background"() {
    const top = file("proj/sim/top.sp");
    const api = await extensionApi();
    await vscode.commands.executeCommand("vscode.openWith", top, "rnl.viewer");
    const before = fs.readFileSync(top.fsPath, "utf8");
    await api.probes.until(top.fsPath, drawn);
    const backupFolder = path.join(workspace, "backup-test");
    fs.mkdirSync(backupFolder);
    const destination = vscode.Uri.file(path.join(backupFolder, "top.backup"));
    await api.probes.command(top.fsPath, "toggle-edit");
    await api.probes.edit(top.fsPath, "* edited in the viewer\n");
    await api.probes.until(top.fsPath, (state) => state.dirty);
    await waitForTabDirty(top, true);
    await assert.rejects(api.backup(top, destination), /keeps no backups/);
    assert.deepEqual(fs.readdirSync(backupFolder), []);
    assert.equal(fs.readFileSync(top.fsPath, "utf8"), before);

    await vscode.window.showTextDocument(file("proj/sim/extra.inc"));
    assert.equal(await vscode.workspace.saveAll(false), true);
    withReference(fs.readFileSync(top.fsPath, "utf8"), "* edited in the viewer\n" + before);
    await vscode.commands.executeCommand("vscode.openWith", top, "rnl.viewer");
    await api.probes.until(top.fsPath, (state) => !state.dirty);
    await waitForTabDirty(top, false);
  },

  async "the custom editor reverts unsaved changes back to the file on disk"() {
    const top = file("proj/sim/top.sp");
    const api = await extensionApi();
    const before = fs.readFileSync(top.fsPath, "utf8");
    await api.probes.edit(top.fsPath, "* discard this edit\n");
    await api.probes.until(top.fsPath, (state) => state.dirty);
    await api.revert(top);
    await api.probes.until(top.fsPath, (state) => drawn(state) && !state.dirty);
    assert.equal(fs.readFileSync(top.fsPath, "utf8"), before);
    await vscode.workspace.save(top);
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

  async "library names open a unit and only the unit receives netlist edits"() {
    const api = await extensionApi();
    const all = api.probes;
    const original = fs.readFileSync(file("proj/sim/top.sp").fsPath, "utf8").replace(/^\.include .*\n/gm, "");
    const manifest = JSON.stringify({ format: 2, entries: ["top"], units: { top: { dir: "sim", entry: "cell.sp" } } });
    for (const name of ["rnl.lib.json", "devices.rnl.lib.json", "rnl-library.json"]) {
      const uri = file(`${name}-folder/${name}`);
      const unit = file(`${name}-folder/sim/cell.sp`);
      fs.mkdirSync(path.dirname(unit.fsPath), { recursive: true });
      fs.writeFileSync(unit.fsPath, original);
      fs.writeFileSync(uri.fsPath, manifest);
      await vscode.commands.executeCommand("rnl.openInViewer", uri);
      await all.until(uri.fsPath, (state) => drawn(state) && state.doc.path.endsWith("/sim/cell.sp"));
      await all.command(uri.fsPath, "toggle-edit");
      await all.edit(uri.fsPath, "* edited\n");
      await waitForTabDirty(uri, true);
      await assert.rejects(api.saveAs(uri, uri), /library manifest/);
      await vscode.workspace.save(uri);
      assert.equal(fs.readFileSync(unit.fsPath, "utf8"), "* edited\n" + original);
      assert.equal(fs.readFileSync(uri.fsPath, "utf8"), manifest);
    }
  },

  async "Open in Viewer to the Side opens the file of the text editor shown"() {
    const extra = file("proj/sim/extra.inc");
    await vscode.window.showTextDocument(extra);
    await vscode.commands.executeCommand("rnl.openInViewerToSide");
    const state = await (await probes()).until(extra.fsPath, (s) => s.doc !== null && !s.busy);
    assert.deepEqual(errors(state), []);
  },

  async "the viewer exports SVG and PNG and opens a saved project using the chosen paths"() {
    const uri = file("proj/sim/exports.sp");
    const original = fs.readFileSync(file("proj/sim/top.sp").fsPath, "utf8");
    fs.writeFileSync(uri.fsPath, original);
    const svg = path.join(workspace, "schematic.svg");
    const png = path.join(workspace, "schematic.png");
    const zip = path.join(workspace, "project.zip");
    const extracted = path.join(path.dirname(workspace), "extracted");
    fs.mkdirSync(extracted);
    const all = await probes();
    all.choices.set(uri.fsPath, [
      { dialog: "save", path: svg }, { dialog: "save", path: png }, { dialog: "save", path: zip },
      { dialog: "file", path: zip }, { dialog: "folder", path: extracted },
    ]);
    try {
      await vscode.commands.executeCommand("vscode.openWith", uri, "rnl.viewer");
      await all.until(uri.fsPath, drawn);
      await all.command(uri.fsPath, "export-svg");
      await all.until(uri.fsPath, (state) => /Exported .*schematic\.svg/.test(state.note));
      assert.match(fs.readFileSync(svg, "utf8"), /<svg/);
      await all.command(uri.fsPath, "export-png");
      await all.until(uri.fsPath, (state) => /Exported .*schematic\.png/.test(state.note));
      assert.equal(fs.readFileSync(png).subarray(0, 8).toString("hex"), "89504e470d0a1a0a");
      await all.command(uri.fsPath, "save-project");
      await all.until(uri.fsPath, (state) => /Save Project/.test(state.dialog));
      await all.acceptDialog(uri.fsPath);
      await all.until(uri.fsPath, (state) => /Saved project .*project\.zip/.test(state.note));
      assert.equal(fs.readFileSync(zip).subarray(0, 4).toString("hex"), "504b0304");
      await all.command(uri.fsPath, "open-project");
      const state = await all.until(uri.fsPath, (state) => drawn(state) && /\/extracted\/.*exports\.sp$/.test(state.doc.path));
      assert.equal(fs.readFileSync(path.join(extracted, "sim", "exports.sp"), "utf8"), original);
      assert.equal(fs.readFileSync(path.join(extracted, "models", "m.inc"), "utf8"), "* a model\n");
      assert.deepEqual(errors(state), []);
      assert.deepEqual(all.choices.get(uri.fsPath), []);
    } finally {
      all.choices.delete(uri.fsPath);
    }
  },

  async "solving an included circuit pins the entry only in the saved folder"() {
    const all = await probes();
    const uri = file("proj/sim/parent.sp");
    const child = file("proj/sim/part.inc");
    const original = '* parent\n.include part.inc\nX1 a b cell\n* @RNL(type="header") { @VERSION("0.4") }\n* @RNL { #X1 @PLACE(0, 0) }\n.end\n';
    const part = "* included\n.subckt cell a b\nR3 a b 2k\n* @RNL { #R3 @PLACE(0, 0) }\n.ends\n";
    fs.writeFileSync(uri.fsPath, original);
    fs.writeFileSync(child.fsPath, part);
    const folder = path.join(workspace, "child-solved");
    fs.mkdirSync(folder);
    all.choices.set(uri.fsPath, [{ dialog: "folder", path: folder }]);
    await vscode.commands.executeCommand("vscode.openWith", uri, "rnl.viewer");
    await all.until(uri.fsPath, drawn);
    await vscode.commands.executeCommand("rnl.startAgentControl");
    try {
      const result = await vscode.commands.executeCommand("rnl.viewer.run", "go-level", { name: "cell" }, uri);
      assert.ok(result.ok, JSON.stringify(result));
      await all.command(uri.fsPath, "solve");
      await all.until(uri.fsPath, (s) => s.preview, 120000);
      await waitForTabDirty(uri, false);
      await all.command(uri.fsPath, "solve-save");
      const saved = await all.until(uri.fsPath, (s) => !!s.dialog);
      assert.match(saved.dialog, /Saved 2 solved files into/);
      withReference(fs.readFileSync(path.join(folder, "parent.sp"), "utf8"), original);
      const output = fs.readFileSync(path.join(folder, "part.inc"), "utf8");
      assert.match(output, /type="generated"/);
      assert.doesNotMatch(output, /@USE-PACKAGE/);
      assert.equal(fs.readFileSync(uri.fsPath, "utf8"), original);
      assert.equal(fs.readFileSync(child.fsPath, "utf8"), part);
    } finally {
      all.choices.delete(uri.fsPath);
      await vscode.commands.executeCommand("rnl.stopAgentControl");
    }
  },

  async "the viewer saves both a solved netlist and a folder with the actual dependencies"() {
    const all = await probes();
    const fixture = fs.readFileSync(file("proj/sim/top.sp").fsPath, "utf8").replace(/^\.include .*\n/gm, "");
    const single = file("proj/sim/solve-one.sp");
    const singleOutput = path.join(workspace, "one-solved.sp");
    const oneSource = Buffer.from(fixture.replace(/^.*\n/, "* caf\xe9\n"), "latin1");
    fs.writeFileSync(single.fsPath, oneSource);
    all.choices.set(single.fsPath, [{ dialog: "save", path: singleOutput }]);
    await vscode.commands.executeCommand("vscode.openWith", single, "rnl.viewer");
    await all.until(single.fsPath, drawn);
    await all.command(single.fsPath, "solve");
    await all.until(single.fsPath, (state) => state.preview, 120000);
    await all.command(single.fsPath, "solve-save-utf8");
    const saved = await all.until(single.fsPath, (state) => /Saved the solved copy as|The copy was not saved/.test(state.dialog));
    assert.match(saved.dialog, /Saved the solved copy as/);
    assert.match(fs.readFileSync(singleOutput, "utf8"), /caf\xe9/);
    assert.deepEqual(fs.readFileSync(single.fsPath), oneSource);
    all.choices.delete(single.fsPath);

    const multiple = file("proj/sim/solve-many.sp");
    const dependency = file("proj/sim/include/model.inc").fsPath;
    const folder = path.join(path.dirname(workspace), "solve-copy");
    const manySource = fixture.replace("R1 a", ".include include/model.inc\nR1 a");
    const model = Buffer.from("* model caf\xe9\r\n", "latin1");
    fs.mkdirSync(path.dirname(dependency));
    fs.mkdirSync(folder);
    fs.writeFileSync(multiple.fsPath, manySource);
    fs.writeFileSync(dependency, model);
    all.choices.set(multiple.fsPath, [{ dialog: "folder", path: folder }]);
    await vscode.commands.executeCommand("vscode.openWith", multiple, "rnl.viewer");
    await all.until(multiple.fsPath, drawn);
    await all.command(multiple.fsPath, "solve");
    await all.until(multiple.fsPath, (state) => state.preview, 120000);
    await all.command(multiple.fsPath, "solve-save");
    const state = await all.until(multiple.fsPath, (state) => /along with 1 other file copied|The copy was not saved/.test(state.dialog));
    assert.match(state.dialog, /along with 1 other file copied/);
    assert.match(fs.readFileSync(path.join(folder, "solve-many.sp"), "utf8"), /\.include include\/model\.inc/);
    assert.deepEqual(fs.readFileSync(path.join(folder, "include", "model.inc")), model);
    assert.deepEqual(fs.readFileSync(dependency), model);
    assert.equal(fs.readFileSync(multiple.fsPath, "utf8"), manySource);
    assert.deepEqual(errors(state), []);
    all.choices.delete(multiple.fsPath);
  },

  async "editing an in-memory netlist does not dirty the native tab or fail Save All"() {
    const scratch = file("proj/sim/scratch.sp");
    const initial = fs.readFileSync(file("proj/sim/top.sp").fsPath, "utf8");
    fs.writeFileSync(scratch.fsPath, initial);
    await vscode.commands.executeCommand("vscode.openWith", scratch, "rnl.viewer");
    const all = await probes();
    const before = await all.until(scratch.fsPath, drawn);
    await all.openText(scratch.fsPath, initial.replace(/^\.include .*\n/gm, ""));
    await all.until(scratch.fsPath, (state) => drawn(state) && state.doc.path !== before.doc.path);
    await all.command(scratch.fsPath, "toggle-edit");
    await all.edit(scratch.fsPath, "* unsaved clipboard edit\n");
    await all.until(scratch.fsPath, (state) => state.dirty);
    assert.equal(await vscode.workspace.saveAll(false), true);
    await waitForTabDirty(scratch, false);
    assert.equal(fs.readFileSync(scratch.fsPath, "utf8"), initial);
  },

  async "native Save As copies the clipboard netlist and its unapplied edits"() {
    const uri = file("proj/sim/clipboard-save-as.sp");
    const initial = fs.readFileSync(file("proj/sim/top.sp").fsPath, "utf8");
    const clipboard = [
      "* clipboard Ω",
      "R1 left right 2k",
      '* @RNL(type="header") { @VERSION("0.4") }',
      "* @RNL { #R1 @PLACE(0, 0) }",
      ".end",
      "",
    ].join("\n");
    fs.writeFileSync(uri.fsPath, initial);
    const api = await extensionApi();
    const all = api.probes;
    all.clipboard = clipboard;
    await vscode.commands.executeCommand("vscode.openWith", uri, "rnl.viewer");
    await all.until(uri.fsPath, drawn);
    await all.command(uri.fsPath, "load-clipboard");
    await all.until(uri.fsPath, (state) => /Load from Clipboard/.test(state.dialog));
    await all.acceptDialog(uri.fsPath);
    await all.until(uri.fsPath, (state) => drawn(state) && state.doc.path === "/clipboard.sp");

    const copy = file("proj/sim/clipboard-copy.sp");
    await api.saveAs(uri, copy);
    withReference(fs.readFileSync(copy.fsPath, "utf8"), clipboard);

    const edit = "* unapplied edit\n";
    await all.command(uri.fsPath, "toggle-edit");
    await all.edit(uri.fsPath, edit);
    await all.until(uri.fsPath, (state) => state.dirty);
    await waitForTabDirty(uri, false);
    const edited = file("proj/sim/clipboard-edited-copy.sp");
    await api.saveAs(uri, edited);
    withReference(fs.readFileSync(edited.fsPath, "utf8"), edit + clipboard);
    assert.equal(fs.readFileSync(uri.fsPath, "utf8"), initial);
  },

  async "Save As copies the visible undo while a native save acknowledgement is held"() {
    const uri = file("proj/sim/undo-before-ack.sp");
    const copy = file("proj/sim/undo-copy.sp");
    const original = fs.readFileSync(file("proj/sim/top.sp").fsPath, "utf8");
    fs.writeFileSync(uri.fsPath, original);
    const api = await extensionApi();
    const all = api.probes;
    await vscode.commands.executeCommand("vscode.openWith", uri, "rnl.viewer");
    await all.until(uri.fsPath, drawn);
    await all.command(uri.fsPath, "toggle-edit");
    await all.edit(uri.fsPath, "* saved edit\n");
    await waitForTabDirty(uri, true);
    await all.until(uri.fsPath, (state) => state.dirty);
    all.deliverThrough.set(uri.fsPath, 0);
    try {
      await vscode.workspace.save(uri);
      assert.equal(fs.readFileSync(uri.fsPath, "utf8"), "* saved edit\n" + original);
      await all.panels.get(uri.fsPath).webview.postMessage({ rnl: 1, probe: "edit", replace: true, text: original });
      await all.until(uri.fsPath, (state) => !state.dirty);
      await api.saveAs(uri, copy);
      assert.equal(fs.readFileSync(copy.fsPath, "utf8"), original);
    } finally {
      all.deliverThrough.delete(uri.fsPath);
    }
    await all.until(uri.fsPath, (state) => state.dirty);
    await waitForTabDirty(uri, true);
    await vscode.workspace.save(uri);
    await all.until(uri.fsPath, (state) => !state.dirty);
    assert.equal(fs.readFileSync(uri.fsPath, "utf8"), original);
  },

  async "Save As and Save use the visible undo between two save acknowledgements"() {
    const uri = file("proj/sim/split.sp");
    const copy = file("proj/sim/split-copy.sp");
    const original = fs.readFileSync(file("proj/sim/top.sp").fsPath, "utf8");
    const first = "* B1\n" + original;
    const second = "* B2\n" + original;
    fs.writeFileSync(uri.fsPath, original);
    const api = await extensionApi();
    const all = api.probes;
    await vscode.commands.executeCommand("vscode.openWith", uri, "rnl.viewer");
    await all.until(uri.fsPath, drawn);
    await all.command(uri.fsPath, "toggle-edit");
    const type = async (text) => {
      await all.panels.get(uri.fsPath).webview.postMessage({ rnl: 1, probe: "edit", replace: true, text });
      await waitForTabDirty(uri, true);
    };
    all.deliverThrough.set(uri.fsPath, 0);
    try {
      for (const text of [first, second]) {
        await type(text);
        await vscode.workspace.save(uri);
        await waitForTabDirty(uri, false);
        assert.equal(fs.readFileSync(uri.fsPath, "utf8"), text);
      }
      await type(first);
      await all.until(uri.fsPath, (state) => state.dirty);
      await api.saveAs(uri, copy);
      assert.equal(fs.readFileSync(copy.fsPath, "utf8"), first);
      all.deliverThrough.set(uri.fsPath, 1);
      await all.until(uri.fsPath, (state) => !state.dirty);
      await api.saveAs(uri, copy);
      const copied = fs.readFileSync(copy.fsPath, "utf8");
      assert.equal(fs.readFileSync(uri.fsPath, "utf8"), second);
      await vscode.workspace.save(uri);
      assert.deepEqual([copied, fs.readFileSync(uri.fsPath, "utf8")], [first, first]);
      all.deliverThrough.set(uri.fsPath, 2);
      await all.until(uri.fsPath, (state) => state.dirty);
    } finally {
      all.deliverThrough.delete(uri.fsPath);
    }
    await all.until(uri.fsPath, (state) => !state.dirty);
    await waitForTabDirty(uri, false);
    assert.equal(fs.readFileSync(uri.fsPath, "utf8"), first);
  },

  async "the first comment creates a sidecar and a reply writes into it"() {
    const uri = file("proj/sim/review.sp");
    const sidecar = uri.fsPath + ".comment.rnl";
    const before = fs.readFileSync(file("proj/sim/top.sp").fsPath, "utf8");
    fs.writeFileSync(uri.fsPath, before);
    await vscode.commands.executeCommand("vscode.openWith", uri, "rnl.viewer");
    const all = await probes();
    await all.until(uri.fsPath, (s) => drawn(s) && s.commentTarget?.kind === "comment-file" && !s.commentTarget.exists);
    await all.comment(uri.fsPath, "write", { op: { op: "add-comment", anchor: "#R1", text: "Review R1" }, person: true });
    await all.until(uri.fsPath, (s) => s.dialog.includes("Where New Comments Go"));
    assert.equal(fs.existsSync(sidecar), false);
    await all.acceptDialog(uri.fsPath, "Choose");
    const added = await all.until(uri.fsPath, (s) => s.commentResult);
    assert.ok(added.commentResult.value?.id, JSON.stringify(added.commentResult));
    const { id, path: commentPath } = added.commentResult.value;
    assert.match(fs.readFileSync(sidecar, "utf8"), /\.include "review\.sp"\n/);
    await all.comment(uri.fsPath, "write", { op: { op: "reply", to: id, text: "Checked R1" }, file: commentPath });
    const replied = await all.until(uri.fsPath, (s) => s.comments.some((c) => c.text === "Checked R1"));
    assert.ok(replied.doc.path.endsWith("/review.sp.comment.rnl"));
    assert.match(fs.readFileSync(sidecar, "utf8"), /text="Checked R1"/);
    assert.equal(fs.readFileSync(uri.fsPath, "utf8"), before);
    assert.deepEqual(errors(replied), []);
  },

  async "an agent's new comment file appears and its edited comment reloads from disk"() {
    const uri = file("proj/sim/observed.sp");
    const sidecar = uri.fsPath + ".COMMENT.RNL";
    fs.writeFileSync(uri.fsPath, fs.readFileSync(file("proj/sim/top.sp").fsPath));
    fs.writeFileSync(uri.fsPath + ".other.comment.rnl", '* comments\n.include "review.sp"\n');
    await vscode.commands.executeCommand("vscode.openWith", uri, "rnl.viewer");
    const all = await probes();
    await all.until(uri.fsPath, (s) => drawn(s) && s.commentTarget?.kind === "comment-file" && !s.commentTarget.exists);
    const before = '* comments\n.include "observed.sp"\n* @RNL(type="comment", id="c1", anchor="#R1", text="Review from disk") {}\n';
    fs.writeFileSync(sidecar, before);
    const found = await all.until(uri.fsPath, (s) => s.commentBar.includes("observed.sp.COMMENT.RNL"));
    assert.ok(found.doc.path.endsWith("/observed.sp"));
    assert.doesNotMatch(found.commentBar, /other\.comment\.rnl/);
    await all.comment(uri.fsPath, "open");
    await all.until(uri.fsPath, (s) => s.comments.some((c) => c.id === "c1" && c.text === "Review from disk"));
    fs.writeFileSync(sidecar, before.replace("Review from disk", "Updated from disk"));
    const updated = await all.until(uri.fsPath, (s) => s.comments.some((c) => c.id === "c1" && c.text === "Updated from disk"));
    assert.ok(updated.doc.path.endsWith("/observed.sp.COMMENT.RNL"));
    assert.deepEqual(errors(updated), []);
  },

  async "a comment in a read-only netlist is saved under a new name"() {
    const uri = file("proj/sim/read-only.sp");
    const copy = file("proj/sim/read-only-copy.sp");
    const before = fs.readFileSync(file("proj/sim/top.sp").fsPath, "utf8");
    fs.writeFileSync(uri.fsPath, before);
    const mode = fs.statSync(uri.fsPath).mode;
    fs.chmodSync(uri.fsPath, 0o444);
    const all = await probes();
    try {
      await vscode.commands.executeCommand("vscode.openWith", uri, "rnl.viewer");
      await all.until(uri.fsPath, (s) => drawn(s) && s.commentTarget?.kind === "comment-file" && !s.commentTarget.exists);
      await all.comment(uri.fsPath, "choose-target");
      await all.until(uri.fsPath, (s) => s.dialog.includes("Where New Comments Go"));
      await all.comment(uri.fsPath, "use-netlist");
      await all.until(uri.fsPath, (s) => s.commentTarget?.kind === "netlist");
      all.choices.set(uri.fsPath, [{ dialog: "save", purpose: "comment-copy", path: copy.fsPath }]);
      await all.comment(uri.fsPath, "write", { op: { op: "add-comment", text: "Comment in a copy" }, person: true });
      await all.until(uri.fsPath, (s) => s.dialog.includes("Save Comment Copy") || s.commentResult);
      await all.acceptDialog(uri.fsPath, "Save As");
      const saved = await all.until(uri.fsPath, (s) => s.commentResult);
      assert.match(saved.commentResult.value?.path ?? "", /\/read-only-copy\.sp$/, JSON.stringify(saved.commentResult));
      assert.equal(fs.readFileSync(uri.fsPath, "utf8"), before);
      assert.match(fs.readFileSync(copy.fsPath, "utf8"), /text="Comment in a copy"/);
      assert.deepEqual(errors(saved), []);
    } finally {
      all.choices.delete(uri.fsPath);
      fs.chmodSync(uri.fsPath, mode);
    }
  },

  async "New Window makes an independent tab and carries applied but unsaved edits"() {
    const uri = file("proj/sim/new-tab.sp");
    const text = fs.readFileSync(file("proj/sim/top.sp").fsPath, "utf8");
    fs.writeFileSync(uri.fsPath, text);
    const api = await extensionApi();
    const all = api.probes;
    await vscode.commands.executeCommand("vscode.openWith", uri, "rnl.viewer");
    await all.until(uri.fsPath, drawn);
    await all.command(uri.fsPath, "toggle-edit");
    await all.edit(uri.fsPath, "* applied in the first tab\n");
    await all.command(uri.fsPath, "apply-edits");
    await all.until(uri.fsPath, (state) => drawn(state) && state.dirty);
    await all.command(uri.fsPath, "new-window");
    const sibling = await untilValue(() => vscode.window.tabGroups.all.flatMap(({ tabs }) => tabs)
      .find(({ input }) => input instanceof vscode.TabInputCustom && input.uri.fsPath === uri.fsPath && input.uri.query));
    const opened = sibling.input.uri;
    await all.until(opened.toString(), (state) => drawn(state) && state.dirty);
    assert.equal(fs.readFileSync(uri.fsPath, "utf8"), text);
    await api.revert(opened);
    await all.until(opened.toString(), (state) => drawn(state) && !state.dirty);
    assert.equal((await all.until(uri.fsPath, (state) => state.dirty)).dirty, true);
    await api.revert(uri);
    await all.until(uri.fsPath, (state) => drawn(state) && !state.dirty);
  },

  async "a bundled public package opens in a new tab from the Library and from New Window"() {
    const uri = file("proj/sim/package-tab.sp");
    fs.copyFileSync(file("proj/sim/top.sp").fsPath, uri.fsPath);
    const api = await extensionApi();
    const all = api.probes;
    await vscode.commands.executeCommand("vscode.openWith", uri, "rnl.viewer");
    await all.until(uri.fsPath, drawn);
    const openPackage = (shiftKey) => all.panels.get(uri.fsPath).webview.postMessage({ rnl: 1, probe: "open-bundled", shiftKey });
    const packageShown = (state) => !state.busy && state.doc?.path?.endsWith("/acme/1.0/acme.rnl");
    const shifted = await siblingTab(uri, () => openPackage(true));
    assert.equal((await all.until(shifted, packageShown)).dirty, false);
    await openPackage(false);
    await all.until(uri.fsPath, packageShown);
    const copy = file("proj/sim/package-copy.rnl");
    const original = path.join(process.env.RNL_TEST_PACKAGES, "acme", "1.0", "acme.rnl");
    await api.saveAs(uri, copy);
    assert.deepEqual(fs.readFileSync(copy.fsPath), fs.readFileSync(original));
    const duplicated = await siblingTab(uri, () => all.command(uri.fsPath, "new-window"));
    assert.equal((await all.until(duplicated, packageShown)).dirty, false);
  },

  async "New Window keeps applied clipboard edits through Reload"() {
    const uri = file("proj/sim/clipboard-tab.sp");
    const text = fs.readFileSync(file("proj/sim/top.sp").fsPath, "utf8");
    fs.writeFileSync(uri.fsPath, text);
    const all = await probes();
    await vscode.commands.executeCommand("vscode.openWith", uri, "rnl.viewer");
    await all.until(uri.fsPath, drawn);
    await all.openText(uri.fsPath, text.replace(/^\.include .*\n/gm, ""));
    await all.until(uri.fsPath, (state) => drawn(state) && state.doc.path === "/clipboard.sp");
    const key = await siblingTab(uri, () => all.command(uri.fsPath, "new-window"));
    const before = await all.until(key, (state) => drawn(state) && state.doc.path === "/clipboard.sp");
    await all.command(key, "toggle-edit");
    await all.edit(key, "* edited in the new tab\nR271 a b 1k\n");
    await all.command(key, "apply-edits");
    const applied = await all.until(key, (state) => drawn(state) && state.doc.objects > before.doc.objects);
    await all.command(key, "reload");
    await all.until(key, (state) => /Changes Not Saved/.test(state.dialog));
    await all.acceptDialog(key, "Don't Save");
    const reloaded = await all.until(key, (state) => drawn(state) && state.builds > applied.builds);
    assert.equal(reloaded.doc.objects, applied.doc.objects);
    assert.equal(fs.readFileSync(uri.fsPath, "utf8"), text);
  },

  async "clipboard, drop, and Check for Updates use the VS Code host"() {
    const initial = file("proj/sim/host-actions.sp");
    const dropped = file("proj/sim/host-drop.sp");
    const text = fs.readFileSync(file("proj/sim/top.sp").fsPath, "utf8").replace(/^\.include .*\n/gm, "");
    fs.writeFileSync(initial.fsPath, text);
    fs.writeFileSync(dropped.fsPath, text);
    const all = await probes();
    all.clipboard = text;
    await vscode.commands.executeCommand("vscode.openWith", initial, "rnl.viewer");
    await all.until(initial.fsPath, drawn);
    await all.command(initial.fsPath, "load-clipboard");
    await all.until(initial.fsPath, (state) => /Load from Clipboard/.test(state.dialog));
    await all.acceptDialog(initial.fsPath);
    await all.until(initial.fsPath, (state) => drawn(state) && state.doc.path === "/clipboard.sp");
    await all.drop(initial.fsPath);
    await all.until(initial.fsPath, (state) => /did not provide the path/.test(state.dialog));
    await all.acceptDialog(initial.fsPath);
    await all.until(initial.fsPath, (state) => !state.dialog);
    await all.drop(initial.fsPath, dropped.toString());
    const state = await all.until(initial.fsPath, (state) => drawn(state) && /\/host-drop\.sp$/.test(state.doc.path));
    const library = file("proj/rnl.lib.json");
    fs.writeFileSync(library.fsPath, JSON.stringify({
      format: 2, entries: ["top"], units: { top: { dir: "sim", entry: "top.sp" } },
    }));
    await all.drop(initial.fsPath, library.toString());
    await all.until(initial.fsPath, (s) => drawn(s) && /\/sim\/top\.sp$/.test(s.doc.path));
    await all.command(initial.fsPath, "check-updates");
    const url = await untilValue(() => all.links.at(-1));
    assert.equal(url, "https://github.com/rich-netlist/rnl/releases");
    assert.deepEqual(errors(state), []);
  },

  async "an open link opens an authorized file beside the current editor and Minimal Mode is per tab"() {
    const top = file("link # & + %.sp");
    const text = fs.readFileSync(file("proj/sim/top.sp").fsPath, "utf8").replace(/^\.include .*\n/gm, "");
    fs.writeFileSync(top.fsPath, text);
    const api = await extensionApi();
    const link = (fsPath) => vscode.Uri.parse(`${vscode.env.uriScheme}://rich-netlist.rnl-viewer/open?file=${encodeURIComponent(fsPath)}`);
    const outsideRoot = fs.mkdtempSync(path.join(tmpdir(), "rnl-vscode-denied-"));
    const outside = path.join(outsideRoot, "outside-link.sp");
    try {
      fs.writeFileSync(outside, text);
      await assert.rejects(api.openLink(link(outside)), /an existing file .*already read/);
    } finally {
      fs.rmSync(outside, { force: true });
      fs.rmdirSync(outsideRoot);
    }
    const config = vscode.workspace.getConfiguration("rnl", top);
    const start = vscode.window.tabGroups.activeTabGroup.viewColumn;
    await config.update("startMinimal", true, vscode.ConfigurationTarget.Workspace);
    try {
      const opened = await api.openLink(link(top.fsPath));
      const key = opened.toString();
      const state = await api.probes.until(key, (state) => drawn(state) && state.minimal);
      assert.equal(opened.fsPath, top.fsPath);
      assert.notEqual(vscode.window.tabGroups.activeTabGroup.viewColumn, start);
      await vscode.commands.executeCommand("rnl.toggleMinimal");
      await api.probes.until(key, (state) => drawn(state) && !state.minimal);
      assert.equal(vscode.workspace.getConfiguration("rnl", top).get("startMinimal"), true);
      assert.equal(fs.readFileSync(top.fsPath, "utf8"), text);
      assert.deepEqual(errors(state), []);
    } finally {
      await config.update("startMinimal", undefined, vscode.ConfigurationTarget.Workspace);
    }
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
