// The RNL Viewer in VS Code: a custom editor (`rnl.viewer`) that shows a netlist of the workspace as the desktop viewer
// shows it, the web viewer's page in a webview (page.mjs), whose files the host reads for it (host.mjs) by the local
// program's rules (roots.mjs). It is offered for the files the viewer lists (`contributes.customEditors` of package.json,
// from the core's formats), beside the text editor, never in its place unless the user says so
// (`workbench.editorAssociations`); "RNL: Open in Viewer" and "RNL: Open in Viewer to the Side" open the file of the
// editor shown, or the one chosen in the Explorer. A file that changes on disk is read again at once, as when an agent
// writes it (`rnl.reloadOnChange`).

import * as vscode from "vscode";
import { randomBytes, randomUUID } from "node:crypto";
import { promises as fs } from "node:fs";
import path from "node:path";

import { AgentControl, uriCommand } from "./agent-control.mjs";
import { AgentPage } from "./agent-page.mjs";
import { Host } from "./host.mjs";
import { allowedFile, openFileFilters, uriFile } from "./entry-points.mjs";
import { ViewerDocument } from "./document.mjs";
import { SavePreparation } from "./save-preparation.mjs";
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
const SESSION_QUERY = "rnl-session=";
const CONTROL_TOKEN = "RNL_VIEWER_CONTROL";
const CONTROL_ADDRESS = "RNL_VIEWER_CONTROL_URL";

let settings = null;
let stopAgentControl = null;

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
  deliverThrough = new Map();
  states = new Map();
  panels = new Map();
  listeners = new Set();
  choices = new Map();
  links = [];
  clipboard = "";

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

  acceptDialog(file, label) {
    return this.panels.get(file)?.webview.postMessage({ rnl: 1, probe: "accept-dialog", label });
  }

  comment(file, action, request) {
    return this.panels.get(file)?.webview.postMessage({ rnl: 1, probe: "comment", action, request });
  }

  drop(file, uri) {
    return this.panels.get(file)?.webview.postMessage({ rnl: 1, probe: "drop", uri });
  }

  choose(file, { dialog, purpose }) {
    const choice = this.choices.get(file)?.shift();
    if (!choice || choice.dialog !== dialog || (choice.purpose && choice.purpose !== purpose)) throw new Error(`unexpected ${dialog} dialog`);
    return choice.path;
  }
}

class ViewerProvider {
  changes = new vscode.EventEmitter();
  onDidChangeCustomDocument = this.changes.event;
  documents = new Map();
  panels = new Map();
  agentPages = new Map();
  launches = new Map();

  constructor(context, probes) {
    this.context = context;
    this.probes = probes;
  }

  openCustomDocument(uri) {
    if (uri.scheme !== "file") throw new Error(vscode.l10n.t("RNL Viewer needs a file on disk."));
    const document = new ViewerDocument(uri, (doc) => this.changes.fire({ document: doc }), (doc) => this.clearDirty(doc), vscode.l10n.t);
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
    if (destination.scheme !== "file") throw new Error(vscode.l10n.t("RNL Viewer needs a file on disk."));
    return document.saveAs(destination.fsPath, token);
  }

  async revertCustomDocument(document) {
    document.revert();
  }

  backupCustomDocument(document) {
    return document.backup();
  }

  async openTab(file, roots, session, column) {
    if (this.launches.size >= 8) throw new Error(vscode.l10n.t("Wait for the open viewer tabs to finish starting."));
    const uri = vscode.Uri.file(file).with({ query: SESSION_QUERY + randomUUID() });
    const key = uri.toString();
    const expires = setTimeout(() => this.launches.delete(key), 30000);
    expires.unref();
    this.launches.set(key, { roots, session, expires });
    try {
      await vscode.commands.executeCommand("vscode.openWith", uri, VIEW_TYPE, column);
    } catch (error) {
      clearTimeout(expires);
      this.launches.delete(key);
      throw error;
    }
    return uri;
  }

  async openLink(uri) {
    const file = uriFile(uri, vscode.env.uriScheme, this.context.extension.id, vscode.l10n.t);
    const grants = [await workspaceRoots(), ...[...this.documents.values()].flatMap((doc) => doc.host ? [doc.host.roots] : [])];
    for (const roots of grants) {
      const real = await allowedFile(file, roots).catch(() => null);
      if (real) return this.openTab(real, roots.copy(), null, vscode.ViewColumn.Beside);
    }
    throw new Error(vscode.l10n.t("The link must name an existing file the RNL Viewer can already read."));
  }

  toggleMinimal() {
    const active = vscode.window.tabGroups.activeTabGroup.activeTab?.input;
    if (!(active instanceof vscode.TabInputCustom) || active.viewType !== VIEW_TYPE) return;
    return this.panels.get(active.uri.toString())?.webview.postMessage({ rnl: 1, command: "toggle-minimal" });
  }

  agentPage(uri) {
    const ready = (key) => {
      const page = this.agentPages.get(key);
      return page?.ready ? page : null;
    };
    if (uri !== undefined) return uri instanceof vscode.Uri ? ready(uri.toString()) : null;
    const active = vscode.window.tabGroups.activeTabGroup.activeTab?.input;
    if (active instanceof vscode.TabInputCustom && active.viewType === VIEW_TYPE) return ready(active.uri.toString());
    // The user may be typing in an agent panel or in the text editor beside the Viewer.
    const visible = [...this.panels].filter(([, panel]) => panel.visible);
    return visible.map(([key]) => ready(key)).find(Boolean) ?? null;
  }

  async resolveCustomEditor(document, panel) {
    const { context } = this;
    const pageDir = vscode.Uri.joinPath(context.extensionUri, ...PAGE.split("/"));
    panel.webview.options = { enableScripts: true, localResourceRoots: [pageDir] };
    const key = document.uri.toString();
    const launch = this.launches.get(key);
    if (launch) {
      clearTimeout(launch.expires);
      this.launches.delete(key);
    }
    const existingGrants = document.uri.query.startsWith(SESSION_QUERY);
    const probeFile = existingGrants ? key : document.uri.fsPath;
    const disposables = [];
    this.panels.set(key, panel);
    const agent = new AgentPage(panel.webview);
    this.agentPages.set(key, agent);
    disposables.push(agent);
    try {
      const roots = launch?.roots ?? await workspaceRoots();
      const initial = await (existingGrants ? allowedFile : chosenFile)(document.uri.fsPath, roots);
      const watcher = new Watcher(watchCommentDirectory);
      disposables.push(watcher);
      const bundled = (this.probes && process.env.RNL_TEST_PACKAGES) || path.join(context.extensionUri.fsPath, PACKAGES);
      const resource = vscode.Uri.file(document.uri.fsPath);
      const config = vscode.workspace.getConfiguration("rnl", resource);
      const host = new Host({
        initial,
        roots,
        watcher,
        settings: await viewerSettings(context),
        bundled: await fs.stat(bundled).then(() => bundled, () => null),
        version: context.extension.packageJSON.version,
        language: vscode.env.language,
        minimal: config.get("startMinimal", false),
        startupSession: launch?.session,
        existingGrants,
        reloadOnChange: config.get("reloadOnChange", true),
        configuredPaths: configuredPaths(config.get("path", []), resource),
        core: () => this.core ??= fs.readFile(path.join(pageDir.fsPath, "core", "rnl_runtime_wasm.wasm")).then(loadCore),
        choose: (options) => this.probes?.choices.has(probeFile) ? this.probes.choose(probeFile, options) : chooseFile(options, initial, host.core),
        platform: {
          readClipboard: () => this.probes ? this.probes.clipboard : vscode.env.clipboard.readText(),
          browse: async (url) => {
            if (this.probes) this.probes.links.push(url);
            else if (!await vscode.env.openExternal(vscode.Uri.parse(url))) throw new Error(vscode.l10n.t("VS Code could not open the link."));
          },
          openTab: (file, grants, session) => this.openTab(file, grants, session, vscode.ViewColumn.Active),
        },
      });
      await host.prepareInitial();
      document.host = host;
      const saves = new SavePreparation(agent, vscode.l10n.t);
      document.prepareSave = (entry, files, saveAs, token) => saves.prepare(entry, files, saveAs, token);
      const { probes } = this;
      disposables.push(panel.webview.onDidReceiveMessage(async (message) => {
        if (probes && message?.rnl === 1 && message.probe) return probes.told(probeFile, panel, message.probe);
        if (!message || message.rnl !== 1) return;
        if (agent.receive(message) || saves.receive(message)) return;
        if (message.kind === "edits") { document.sync(message); return; }
        if (typeof message.id !== "number") return;
        const answer = await host.answer(message);
        if (answer.value && message.kind === "api" && message.route?.startsWith("api/changes?")) {
          const updates = document.updates(message.documentVersion);
          const through = probes?.deliverThrough.get(probeFile);
          answer.value.documentUpdates = through === undefined ? updates : updates.filter((u) => u.version <= through);
          answer.value.documentIdle = document.idle;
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
      this.documents.delete(key);
      this.panels.delete(key);
      this.agentPages.delete(key);
      this.probes?.panels.delete(probeFile);
      this.probes?.states.delete(probeFile);
    });
  }
}

async function workspaceRoots() {
  const roots = new Roots();
  for (const folder of vscode.workspace.workspaceFolders ?? []) {
    if (folder.uri.scheme === "file") await roots.allow(folder.uri.fsPath).catch(() => {});
  }
  return roots;
}

function configuredPaths(values, uri) {
  if (!Array.isArray(values)) return [];
  const workspace = vscode.workspace.getWorkspaceFolder(uri);
  const root = workspace?.uri.scheme === "file" ? workspace.uri.fsPath : null;
  return values.filter((p) => typeof p === "string" && p.length > 0)
    .flatMap((p) => path.isAbsolute(p) ? [path.normalize(p)] : root ? [path.resolve(root, p)] : []);
}

/** A nonrecursive watcher also covers folders the viewer opened outside a VS Code workspace. */
function watchCommentDirectory(dir, changed) {
  const watcher = vscode.workspace.createFileSystemWatcher(new vscode.RelativePattern(vscode.Uri.file(dir), "*"));
  const notify = (uri) => changed(uri.fsPath);
  watcher.onDidCreate(notify);
  watcher.onDidChange(notify);
  watcher.onDidDelete(notify);
  return watcher;
}

/** Only a file or folder returned by a native chooser can grant access outside the current document's roots. */
async function chooseFile({ dialog, start, name, title, action, purpose }, initial, core) {
  const asked = typeof start === "string" ? machinePath(start) : null;
  const dir = asked && path.isAbsolute(asked) ? asked : path.dirname(initial);
  if (dialog === "save" && purpose === "comment-copy") {
    // A save dialog can offer to overwrite an existing file. A comment copy must always be new.
    const folder = (await vscode.window.showOpenDialog({ defaultUri: vscode.Uri.file(dir), title,
      canSelectFolders: true, canSelectFiles: false, canSelectMany: false }))?.[0];
    if (!folder) return;
    if (folder.scheme !== "file") throw new Error(vscode.l10n.t("RNL Viewer needs a file or folder on disk."));
    const nameOfCopy = await vscode.window.showInputBox({
      value: path.basename(name ?? ""),
      prompt: vscode.l10n.t("Name for the comment copy"),
      validateInput: (value) => !value.trim() || /^[.]|[/\\:\x00-\x1f]|[. ]$/.test(value)
        ? vscode.l10n.t("Enter a visible file name without a folder.") : undefined,
    });
    return nameOfCopy === undefined ? undefined : path.join(folder.fsPath, nameOfCopy);
  }
  const defaultUri = vscode.Uri.file(dialog === "save" && typeof name === "string" ? path.join(dir, path.basename(name)) : dir);
  const options = { defaultUri, title: typeof title === "string" ? title : undefined };
  if (dialog === "file" && purpose === "open-file") {
    options.filters = openFileFilters((await core()).formats({ formats: {} }), vscode.l10n.t);
  }
  const label = typeof action === "string" ? action : undefined;
  const selected = dialog === "save"
    ? await vscode.window.showSaveDialog({ ...options, saveLabel: label })
    : (await vscode.window.showOpenDialog({ ...options, openLabel: label, canSelectMany: false,
      canSelectFolders: dialog === "folder", canSelectFiles: dialog === "file" }))?.[0];
  if (selected && selected.scheme !== "file") throw new Error(vscode.l10n.t("RNL Viewer needs a file or folder on disk."));
  return selected?.fsPath;
}

const escape = (text) => text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

/** A page that says why the viewer cannot show the file, and nothing else. */
function failedPage(uri, why) {
  const message = vscode.l10n.t("RNL Viewer cannot show {0}.", uri.fsPath);
  return `<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'"></head>
<body><p>${escape(message)}</p><p>${escape(why)}</p></body></html>`;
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
  const control = new AgentControl({ page: (uri) => provider.agentPage(uri), trusted: () => vscode.workspace.isTrusted });
  const terminal = context.environmentVariableCollection;
  terminal.persistent = false;
  const stop = () => {
    control.stop();
    terminal.delete(CONTROL_TOKEN);
    terminal.delete(CONTROL_ADDRESS);
  };
  stop();
  stopAgentControl = stop;
  const start = async () => {
    if (!vscode.workspace.isTrusted) {
      void vscode.window.showWarningMessage(vscode.l10n.t("RNL Viewer agent control requires a trusted workspace."));
      return;
    }
    try {
      await control.start();
      const info = control.info();
      if (!info) return;
      terminal.replace(CONTROL_TOKEN, info.token);
      terminal.replace(CONTROL_ADDRESS, info.address);
      void vscode.window.showInformationMessage(vscode.l10n.t("RNL Viewer agent control is on. Open a new integrated terminal to use it."));
    } catch {
      void vscode.window.showWarningMessage(vscode.l10n.t("RNL Viewer could not start agent control."));
    }
  };
  const copy = async () => {
    const info = control.info();
    if (!info) {
      void vscode.window.showWarningMessage(vscode.l10n.t("Start RNL Viewer agent control first."));
      return;
    }
    await vscode.env.clipboard.writeText(`control: ${info.address} token=${info.token}`);
    void vscode.window.showInformationMessage(vscode.l10n.t("Copied the RNL Viewer control address and token."));
  };
  const handleUri = async (uri) => {
    if (uri.path === "/run") {
      const request = uriCommand(uri, vscode.env.uriScheme, context.extension.id, (token) => control.accepts(token));
      return control.invoke(request);
    }
    return provider.openLink(uri);
  };
  context.subscriptions.push(
    { dispose: stop },
    provider.changes,
    vscode.window.registerCustomEditorProvider(VIEW_TYPE, provider, {
      webviewOptions: { retainContextWhenHidden: true },
      supportsMultipleEditorsPerDocument: false,
    }),
    vscode.commands.registerCommand("rnl.openInViewer", (uri) => openInViewer(uri, vscode.ViewColumn.Active)),
    vscode.commands.registerCommand("rnl.openInViewerToSide", (uri) => openInViewer(uri, vscode.ViewColumn.Beside)),
    vscode.commands.registerCommand("rnl.toggleMinimal", () => provider.toggleMinimal()),
    vscode.commands.registerCommand("rnl.startAgentControl", start),
    vscode.commands.registerCommand("rnl.copyAgentControlAddress", copy),
    vscode.commands.registerCommand("rnl.stopAgentControl", stop),
    vscode.commands.registerCommand("rnl.viewer.run", (command, args = {}, uri) => control.invoke({ command, args }, uri)),
    vscode.commands.registerCommand("rnl.viewer.state", (uri) => control.invoke({ state: true }, uri)),
    vscode.commands.registerCommand("rnl.viewer.list", (uri) => control.invoke({ list: true }, uri)),
    vscode.window.registerUriHandler({ async handleUri(uri) {
      try { await handleUri(uri); }
      catch (error) {
        // An invalid command link may contain credentials. Never relay it or its parse error.
        const message = uri.path === "/run" ? vscode.l10n.t("The RNL Viewer control link was refused.")
          : vscode.l10n.t("Could not open the RNL Viewer link: {0}", error.message);
        void vscode.window.showWarningMessage(message);
      }
    } }),
  );
  // (the extension's tests see what its pages show; nothing else is given anything)
  return probes ? {
    probes,
    backup: (uri, destination) => provider.backupCustomDocument(provider.documents.get(uri.toString()), { destination }),
    saveAs: (uri, destination) => provider.saveCustomDocumentAs(provider.documents.get(uri.toString()), destination),
    revert: (uri) => provider.revertCustomDocument(provider.documents.get(uri.toString())),
    openLink: (uri) => provider.openLink(uri),
    controlInfo: () => control.info(),
    controlEnvironment: () => ({ token: terminal.get(CONTROL_TOKEN)?.value, address: terminal.get(CONTROL_ADDRESS)?.value }),
    handleUri,
  } : undefined;
}

export function deactivate() {
  stopAgentControl?.();
  stopAgentControl = null;
}
