// The RNL Viewer in VS Code: a custom editor (`rnl.viewer`) that shows a netlist of the workspace as the desktop viewer
// shows it, the web viewer's page in a webview (page.mjs), whose files the host reads for it (host.mjs) by the local
// program's rules (roots.mjs). It is offered for the files the viewer lists (`contributes.customEditors` of package.json,
// from the core's formats), beside the text editor, never in its place unless the user says so
// (`workbench.editorAssociations`); "RNL: Open in Viewer" and "RNL: Open in Viewer to the Side" open the file of the
// editor shown, or the one chosen in the Explorer. A file that changes on disk is read again at once, as when an agent
// writes it (`rnl.reloadOnChange`).

import * as vscode from "vscode";
import { randomBytes } from "node:crypto";
import { promises as fs } from "node:fs";
import path from "node:path";

import { Host } from "./host.mjs";
import { ViewerDocument } from "./document.mjs";
import { WORKERS, pageHtml } from "./page.mjs";
import { Roots, chosenFile } from "./roots.mjs";
import { machinePath } from "./paths.mjs";
import { Watcher } from "./changes.mjs";
import { Settings } from "./settings.mjs";
import { loadCore } from "../../../bindings/runtime-wasm/js/core.js";

/** The custom editor's id, as package.json names it. */
export const VIEW_TYPE = "rnl.viewer";

/** The web viewer's page, as the extension's build puts it (build.mjs). */
const PAGE = "dist/page";
/** The public packages bundled with the extension, when its build has them. */
const PACKAGES = "dist/public-packages";

let settings = null;

/** The user's settings of the viewer, in the extension's global storage, read once. */
function viewerSettings(context) {
  settings ??= Settings.open(path.join(context.globalStorageUri.fsPath, "settings.json"));
  return settings;
}

/** The files of the page that the extension's build wrote: index.html, and the bundles of its Workers it has. */
async function pageFiles(dir) {
  const index = await fs.readFile(path.join(dir, "index.html"), "utf8");
  const workers = {};
  for (const [name, files] of Object.entries(WORKERS)) {
    const there = await Promise.all([files.module, files.wasm].map((f) => fs.stat(path.join(dir, f)).then(() => true, () => false)));
    if (there.every(Boolean)) workers[name] = files;
  }
  return { index, workers };
}

/**
 * What the pages under the extension's tests told (page.mjs `PROBE`), in VS Code's test mode only: the last of each, by
 * the path of its file, and a way to send one a command.
 */
class Probes {
  states = new Map();
  panels = new Map();
  listeners = new Set();
  choices = new Map();

  told(file, panel, state) {
    this.states.set(file, state);
    this.panels.set(file, panel);
    for (const listener of this.listeners) listener(file, state);
  }

  /** Resolve with the state of the page of `file` that `test` accepts, once it tells one; reject after `ms`. */
  until(file, test, ms = 60000) {
    return new Promise((resolve, reject) => {
      const check = (f, state) => {
        if (f !== file || !test(state)) return false;
        this.listeners.delete(check);
        clearTimeout(timer);
        resolve(state);
        return true;
      };
      const timer = setTimeout(() => {
        this.listeners.delete(check);
        reject(new Error(`the page of ${file} did not get there in ${ms} ms: ${JSON.stringify(this.states.get(file) ?? null)}`));
      }, ms);
      this.listeners.add(check);
      const now = this.states.get(file);
      if (now) check(file, now);
    });
  }

  command(file, command) {
    return this.panels.get(file)?.webview.postMessage({ rnl: 1, probe: "command", command });
  }

  edit(file, text) {
    return this.panels.get(file)?.webview.postMessage({ rnl: 1, probe: "edit", text });
  }

  openText(file, text) {
    return this.panels.get(file)?.webview.postMessage({ rnl: 1, probe: "open-text", text });
  }

  acceptDialog(file) {
    return this.panels.get(file)?.webview.postMessage({ rnl: 1, probe: "accept-dialog" });
  }

  choose(file, dialog) {
    const choice = this.choices.get(file)?.shift();
    if (!choice || choice.dialog !== dialog) throw new Error(`unexpected ${dialog} dialog`);
    return choice.path;
  }
}

class ViewerProvider {
  changes = new vscode.EventEmitter();
  onDidChangeCustomDocument = this.changes.event;
  documents = new Map();

  constructor(context, probes) {
    this.context = context;
    this.probes = probes;
  }

  openCustomDocument(uri) {
    if (uri.scheme !== "file") throw new Error("RNL Viewer needs a file on disk.");
    const document = new ViewerDocument(uri, (doc) => this.changes.fire({ document: doc }), (doc) => this.clearDirty(doc));
    this.documents.set(uri.toString(), document);
    return document;
  }

  clearDirty(document) {
    if (document.clearing) return;
    const key = document.uri.toString();
    // A dirty text editor of the same file owns its own edits.
    if (!vscode.workspace.textDocuments.some((doc) => doc.uri.toString() === key && doc.isDirty)) {
      document.clearing = true;
      void Promise.resolve(vscode.workspace.save(document.uri)).catch(() => {}).finally(() => {
        document.clearing = false;
        if (document.snapshot.files.length) this.changes.fire({ document });
      });
    }
  }

  saveCustomDocument(document, token) {
    if (document.clearing) return Promise.resolve();
    return document.save(async (names) => {
      const overwrite = vscode.l10n.t("Overwrite");
      const picked = await vscode.window.showWarningMessage(vscode.l10n.t("These files changed on disk: {0}", names.join(", ")),
        { modal: true }, overwrite);
      return picked === overwrite;
    }, token);
  }

  saveCustomDocumentAs(document, destination, token) {
    if (destination.scheme !== "file") throw new Error("RNL Viewer needs a file on disk.");
    return document.saveAs(destination.fsPath, token);
  }

  async revertCustomDocument(document) {
    document.revert();
  }

  backupCustomDocument(document) {
    return document.backup();
  }

  async resolveCustomEditor(document, panel) {
    const { context } = this;
    const pageDir = vscode.Uri.joinPath(context.extensionUri, ...PAGE.split("/"));
    panel.webview.options = { enableScripts: true, localResourceRoots: [pageDir] };
    const roots = new Roots();
    const disposables = [];
    try {
      // the workspace's folders, which the user opened: theirs to give, as the local program's --allow
      for (const folder of vscode.workspace.workspaceFolders ?? []) {
        if (folder.uri.scheme === "file") await roots.allow(folder.uri.fsPath).catch(() => {});
      }
      // the file the user opened in the viewer, as the file named on the local program's command line: its folder, and
      // the one above it, are allowed
      const initial = await chosenFile(document.uri.fsPath, roots);
      const watcher = new Watcher();
      const bundled = path.join(context.extensionUri.fsPath, PACKAGES);
      const probeFile = document.uri.fsPath;
      const config = vscode.workspace.getConfiguration("rnl", document.uri);
      const host = new Host({
        initial,
        roots,
        watcher,
        settings: await viewerSettings(context),
        bundled: await fs.stat(bundled).then(() => bundled, () => null),
        version: context.extension.packageJSON.version,
        language: vscode.env.language,
        reloadOnChange: config.get("reloadOnChange", true),
        configuredPaths: configuredPaths(config.get("path", []), document.uri),
        core: () => this.core ??= fs.readFile(path.join(pageDir.fsPath, "core", "rnl_runtime_wasm.wasm")).then(loadCore),
        choose: (options) => this.probes?.choices.has(probeFile) ? this.probes.choose(probeFile, options.dialog) : chooseFile(options, initial),
      });
      await host.prepareInitial();
      document.host = host;
      const { probes } = this;
      disposables.push(panel.webview.onDidReceiveMessage(async (message) => {
        if (probes && message?.rnl === 1 && message.probe) return probes.told(document.uri.fsPath, panel, message.probe);
        if (!message || message.rnl !== 1) return;
        if (message.kind === "edits") { document.sync(message); return; }
        if (typeof message.id !== "number") return;
        const answer = await host.answer(message);
        if (answer.value && message.kind === "api" && message.route?.startsWith("api/changes?")) {
          answer.value.documentUpdates = document.updates(message.documentVersion);
        }
        void panel.webview.postMessage({ rnl: 1, id: message.id, ...answer });
      }));
      const { index, workers } = await pageFiles(pageDir.fsPath);
      panel.webview.html = pageHtml(index, {
        base: `${panel.webview.asWebviewUri(pageDir).toString()}/`,
        cspSource: panel.webview.cspSource,
        nonce: randomBytes(16).toString("base64"),
        workers,
        probe: probes !== null,
      });
    } catch (e) {
      panel.webview.html = failedPage(document.uri, e instanceof Error ? e.message : String(e));
    }
    panel.onDidDispose(() => {
      disposables.forEach((d) => d.dispose());
      this.documents.delete(document.uri.toString());
    });
  }
}

function configuredPaths(values, uri) {
  if (!Array.isArray(values)) return [];
  const workspace = vscode.workspace.getWorkspaceFolder(uri);
  const root = workspace?.uri.scheme === "file" ? workspace.uri.fsPath : null;
  return values.filter((p) => typeof p === "string" && p.length > 0)
    .flatMap((p) => path.isAbsolute(p) ? [path.normalize(p)] : root ? [path.resolve(root, p)] : []);
}

/** Only a file or folder returned by a native chooser can grant access outside the current document's roots. */
async function chooseFile({ dialog, start, name, title, action }, initial) {
  const asked = typeof start === "string" ? machinePath(start) : null;
  const dir = asked && path.isAbsolute(asked) ? asked : path.dirname(initial);
  const defaultUri = vscode.Uri.file(dialog === "save" && typeof name === "string" ? path.join(dir, path.basename(name)) : dir);
  const options = { defaultUri, title: typeof title === "string" ? title : undefined };
  const label = typeof action === "string" ? action : undefined;
  const selected = dialog === "save"
    ? await vscode.window.showSaveDialog({ ...options, saveLabel: label })
    : (await vscode.window.showOpenDialog({ ...options, openLabel: label, canSelectMany: false,
      canSelectFolders: dialog === "folder", canSelectFiles: dialog === "file" }))?.[0];
  if (selected && selected.scheme !== "file") throw new Error("RNL Viewer needs a file or folder on disk.");
  return selected?.fsPath;
}

const escape = (text) => text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

/** A page that says why the viewer cannot show the file, and nothing else. */
function failedPage(uri, why) {
  return `<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'"></head>
<body><p>RNL Viewer cannot show ${escape(uri.fsPath)}: ${escape(why)}</p></body></html>`;
}

/** The file of a command: the one chosen in the Explorer, else that of the editor shown. */
function fileOf(uri) {
  if (uri instanceof vscode.Uri) return uri;
  const active = vscode.window.tabGroups.activeTabGroup.activeTab?.input;
  return active?.uri instanceof vscode.Uri ? active.uri : vscode.window.activeTextEditor?.document.uri;
}

async function openInViewer(uri, column) {
  const file = fileOf(uri);
  if (!file) {
    void vscode.window.showInformationMessage(vscode.l10n.t("Open a netlist first, or choose one in the Explorer."));
    return;
  }
  await vscode.commands.executeCommand("vscode.openWith", file, VIEW_TYPE, column);
}

export function activate(context) {
  const probes = context.extensionMode === vscode.ExtensionMode.Test ? new Probes() : null;
  const provider = new ViewerProvider(context, probes);
  context.subscriptions.push(
    provider.changes,
    vscode.window.registerCustomEditorProvider(VIEW_TYPE, provider, {
      webviewOptions: { retainContextWhenHidden: true },
      supportsMultipleEditorsPerDocument: false,
    }),
    vscode.commands.registerCommand("rnl.openInViewer", (uri) => openInViewer(uri, vscode.ViewColumn.Active)),
    vscode.commands.registerCommand("rnl.openInViewerToSide", (uri) => openInViewer(uri, vscode.ViewColumn.Beside)),
  );
  // (the extension's tests see what its pages show; nothing else is given anything)
  return probes ? {
    probes,
    backup: (uri, destination) => provider.backupCustomDocument(provider.documents.get(uri.toString()), { destination }),
    revert: (uri) => provider.revertCustomDocument(provider.documents.get(uri.toString())),
  } : undefined;
}

export function deactivate() {}
