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
import { WORKERS, pageHtml } from "./page.mjs";
import { Roots, canonical } from "./roots.mjs";
import { Watcher } from "./changes.mjs";
import { Settings } from "./settings.mjs";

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
}

class ViewerProvider {
  constructor(context, probes) {
    this.context = context;
    this.probes = probes;
  }

  openCustomDocument(uri) {
    return { uri, dispose() {} };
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
      const initial = await canonical(document.uri.fsPath);
      if (initial === null) throw new Error("the file cannot be read");
      await roots.allowFile(initial);
      const watcher = new Watcher();
      await watcher.watch(initial);
      const bundled = path.join(context.extensionUri.fsPath, PACKAGES);
      const host = new Host({
        initial,
        roots,
        watcher,
        settings: await viewerSettings(context),
        bundled: await fs.stat(bundled).then(() => bundled, () => null),
        version: context.extension.packageJSON.version,
        language: vscode.env.language,
        reloadOnChange: vscode.workspace.getConfiguration("rnl").get("reloadOnChange", true),
      });
      const { probes } = this;
      disposables.push(panel.webview.onDidReceiveMessage(async (message) => {
        if (probes && message?.rnl === 1 && message.probe) return probes.told(document.uri.fsPath, panel, message.probe);
        if (!message || message.rnl !== 1 || typeof message.id !== "number") return;
        const answer = await host.answer(message);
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
    panel.onDidDispose(() => disposables.forEach((d) => d.dispose()));
  }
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
  context.subscriptions.push(
    vscode.window.registerCustomEditorProvider(VIEW_TYPE, new ViewerProvider(context, probes), {
      webviewOptions: { retainContextWhenHidden: true },
      supportsMultipleEditorsPerDocument: false,
    }),
    vscode.commands.registerCommand("rnl.openInViewer", (uri) => openInViewer(uri, vscode.ViewColumn.Active)),
    vscode.commands.registerCommand("rnl.openInViewerToSide", (uri) => openInViewer(uri, vscode.ViewColumn.Beside)),
  );
  // (the extension's tests see what its pages show; nothing else is given anything)
  return probes ? { probes } : undefined;
}

export function deactivate() {}
