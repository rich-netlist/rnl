import { m, tr } from "../i18n.js";
// The desktop shell: the page inside the RNL Viewer app (apps/desktop), which reads files and builds
// documents natively and shows the menu bar itself. The only module that uses window.__TAURI__.
// The page reads a document file by file with `reader` (file-reading.js), as in every shell: the app reads the files,
// makes the outline and the reading of one file with the core (reading.rs), and keeps nothing of them but the drawings
// of the reading shown. What is kept, and when it holds, is the page's.

import { hasSketchDrafts } from "../comment-sketch.js";
import { changes, physicalKeyOfBuffer } from "../edits.js";
import { normalizePhysicalPath } from "../library-mounts.js";
import { currentSource } from "../open.js";
import { isPreview as isPreviewDoc, previewExport } from "../solve.js";
import { flushSettings, load } from "../util.js";
import { decide, inform, modal, offer } from "../dialog.js";
import { chooseEntry, listedText, sayListedInPart } from "../incoming.js";
import { sourcePath } from "../source-path.js";
import { fileFormats } from "../formats.js";
import { effectiveRulesVersion, libraryStamps } from "../file-results.js";
import { inOrder } from "../in-order.js";
import { isIsolatedSource, isRemoteSource } from "../network.js";
import { unitOf } from "../units.js";
import { includeStd } from "../standard-package.js";
import { outdatedLayouts } from "../state.js";
import { entrySource } from "../visit-source.js";
import { agentChoice } from "./agent-choice.js";

let pool = [];
let poolReady = Promise.resolve();
const tauri = window.__TAURI__;
// (the options are the third argument: write_project_file and save_image take their file's path, name and kind from its
// headers)
const invoke = (cmd, args, options) => tauri.core.invoke(cmd, args, options);
const choice = agentChoice();
// Native close requests reach the page only while set_dirty is true.
let dirtyFiles = false;
let closeGuard = false;
function syncCloseGuard() {
  const dirty = dirtyFiles || hasSketchDrafts();
  if (dirty === closeGuard) return;
  closeGuard = dirty;
  invoke("set_dirty", { dirty }).catch(() => {});
}

let queued = false;
let wakeControl = null;
let unlistenControl = null;
let controlActive = false;
let controlGen = 0;

// Install the listener before marking the window ready. Keep a notification that arrived while a
// command was running, or between a request for the next command and waiting for the event.
async function controlStart() {
  if (controlActive) {
    const gen = controlGen;
    const enabled = await invoke("control_start");
    if (gen !== controlGen) return false;
    if (!enabled) controlStop();
    return enabled;
  }
  const gen = ++controlGen;
  queued = false;
  const unlisten = await tauri.event.listen("agent-control-queued", () => {
    if (gen !== controlGen) return;
    queued = true;
    wakeControl?.();
  });
  if (gen !== controlGen) {
    unlisten();
    return false;
  }
  let enabled = false;
  try {
    enabled = await invoke("control_start");
    if (enabled && gen === controlGen) {
      unlistenControl = unlisten;
      controlActive = true;
      return true;
    }
    return false;
  } finally {
    if (!enabled || gen !== controlGen) unlisten();
  }
}

function controlStop() {
  controlGen += 1;
  controlActive = false;
  queued = false;
  const unlisten = unlistenControl;
  unlistenControl = null;
  unlisten?.();
  const wake = wakeControl;
  wakeControl = null;
  wake?.();
}

async function controlNext() {
  const gen = controlGen;
  for (;;) {
    if (!controlActive || gen !== controlGen) return null;
    queued = false;
    const next = await invoke("control_next");
    if (!controlActive || gen !== controlGen) return null;
    if (next) return next;
    if (!queued) {
      await new Promise((resolve) => {
        if (!controlActive || gen !== controlGen) return resolve();
        wakeControl = resolve;
      });
      if (!controlActive || gen !== controlGen) return null;
      wakeControl = null;
    }
  }
}

/** A checked save path substitutes for the dialog. The host checks it again at the write. */
async function agentWrite(write) {
  let saved = await write(false);
  if (saved.exists) {
    if (!choice.replaces(saved.exists)) return null;
    saved = await write(true);
  }
  return saved.path;
}

const writeAgentBytes = (path, bytes) => agentWrite((overwrite) =>
  invoke("agent_write", bytes, { headers: { path: encodeURIComponent(path), overwrite: overwrite ? "1" : "0" } }));
// the native menu's check marks and enabled states, in the order the page sets them, the last of each (in-order.js)
const menuState = inOrder(([cmd, args]) => invoke(cmd, args));
// the files given to the Library last, with `opened` for those that joined it by being opened, and their stamps
let poolItems = [];
let stamps = null;
// the version of the core and of the shape of its readings, asked for once
let readingCore = null;
// what each Document given was read with, and the Document shown (commitBuild): its drawings are the app's while
// `drawn` is the number of the last reading that kept drawings (`kept`)
const readOf = new WeakMap();
let shownRead = null;
let kept = 0;
// Windows and macOS file systems ignore case, so a file's format choice is kept by its path in lower case
// there; the core compares the paths it reads the same way (Provider::path_key).
const caseless = /^(Win|Mac)/i.test(navigator.platform || "");

/** A refusal of the app's comment commands (comments.rs) as an Error, with the kind's code and name, as client.js gives it. */
function editError(e) {
  if (!e || typeof e !== "object") return new Error(String(e));
  return Object.assign(new Error(e.error), e.code ? { code: e.code, diagnosticName: e.name, diagnostics: [] } : {});
}

/** A file on disk, named by its path; null for no path. */
const file = (path) => (path ? { name: path, path } : null);

/**
 * What a reading, a solve or an image of `source` takes when it is a unit of a library read in place (units.js), as the
 * app takes it (units.rs `Unit`): its bindings and leaves, and the library's folders; null for any other source.
 */
function unitArgs(source) {
  const unit = unitOf(source);
  if (!unit) return null;
  const { bindings, leaves, package_dirs: packageDirs, search_paths: searchPaths } = unit.library.request(unit.id);
  return { bindings, leaves, packageDirs, searchPaths };
}
/** A file on disk as the Library holds it. */
const libraryItem = (path) => ({ path, name: path, source: file(path) });
// the page's handler for the Library files of a folder dropped (onInclude)
let included = null;
/** The files of a drop with a folder among them, into the Library; the folders listed in part are said, as in every shell. */
function include(dropped) {
  sayListedInPart(dropped);
  included?.(dropped.files.map(libraryItem));
}
// a view of a file of a document (visit-source.js) keeps the file it shows and its entry's own source,
// preserving immutable trust/remote isolation and Format 3 buildContext across windows (never session network grants).
const sessionSource = (source) => {
  if (!source) return null;
  const remote = isRemoteSource(source, { platform: "desktop" });
  const isolated = isIsolatedSource(source, { platform: "desktop" });
  return {
    path: source.path,
    name: source.name,
    text: source.path && !source.readonly && !isolated ? undefined : source.text,
    readonly: source.readonly || (isolated ? true : undefined),
    temporary: source.temporary,
    ...(remote ? { remote: true } : {}),
    ...(isolated ? { isolated: true } : {}),
    ...(source.trust ? { trust: source.trust } : {}),
    ...(source.url ? { url: source.url } : {}),
    ...(source.buildContext ? { buildContext: source.buildContext } : {}),
    ...(source.manifestFormats ? { manifestFormats: source.manifestFormats } : {}),
    ...(source.mountId ? { mountId: source.mountId } : {}),
    ...(source.logicalPath ? { logicalPath: source.logicalPath } : {}),
    ...(source.rulesVersion ? { rulesVersion: source.rulesVersion } : {}),
    ...(source.view ? { view: source.view, entrySource: sessionSource(source.entrySource) } : {}),
  };
};
// Solve > Use Outdated Layouts (outdated-layouts.js): given only when it is on, as the language reads without it
const circuitArgs = () => (outdatedLayouts ? { ignoreCircuit: true } : {});
/** What the app reads a source from: the file at its path, or the text it holds as the file of its name. */
const reading = (source) => source.text === undefined ? { path: source.path } : { name: source.name, text: source.text };
// The cache key, native reads, solve, export and edits must agree on the same package, context, and trust policy.
function readingArgs(source, edits, standard = includeStd()) {
  const isolated = isIsolatedSource(source, { platform: "desktop" });
  const rawContext = source?.buildContext ?? null;
  const bindings = rawContext?.bindings;
  const leaves = rawContext?.leaves;
  const autoInclude = typeof rawContext?.auto_include === "boolean"
    ? rawContext.auto_include
    : load("auto-include", true) === true;
  const includeStandard = typeof rawContext?.include_std === "boolean"
    ? rawContext.include_std
    : standard;
  return {
    ...reading(source),
    edits: edits || null,
    pool: isolated ? [] : pool,
    autoInclude,
    includeStd: includeStandard,
    formats: { ...(source?.manifestFormats || {}), ...fileFormats() },
    unit: isolated ? null : unitArgs(source),
    ...(bindings !== undefined ? { bindings } : {}),
    ...(leaves !== undefined ? { leaves } : {}),
    ...(rawContext ? { context: rawContext } : {}),
    ...(isolated ? { remote: true } : {}),
    ...circuitArgs(),
  };
}
let openingDrop = false;
// the project archive this window opened or saved last, where Save Project offers to save again
let lastProject = null;
// a project's file, by its name within the folder chosen to open the project in, which the app keeps (project.rs)
const writeProjectFile = (relative, bytes) => invoke("write_project_file", bytes, { headers: { path: encodeURIComponent(relative) } });
// the folder the user chose to open a project in, as projectRoot gives it
let projectFolder = null;

/** @type {import("../shell.js").Shell} */
export default {
  platform: "desktop",
  nativeCore: true,
  perFile: true,
  // a file of an earlier version of the language: the release of the old viewer, to download (old-version.js)
  oldViewer: "release",
  sourceForFile(source, document, index) {
    const f = document.files[index], path = sourcePath(document, f);
    if (path.startsWith('<')) return { path, name: f.name, text: f.text, readonly: true };
    if (isIsolatedSource(source, { platform: "desktop" })) {
      const remote = isRemoteSource(source, { platform: "desktop" });
      return {
        path,
        name: f.name || path.split("/").pop(),
        isolated: true,
        ...(remote ? { remote: true } : {}),
        trust: source.trust ?? (remote ? "remote" : "offline-archive"),
        readonly: true,
        ...(source.buildContext ? { buildContext: source.buildContext } : {}),
        ...(source.rulesVersion ? { rulesVersion: source.rulesVersion } : {}),
      };
    }
    return file(source?.physicalPathOf?.(path) ?? path);
  },
  sourceForPath(source, path) {
    if (isIsolatedSource(source, { platform: "desktop" })) {
      const remote = isRemoteSource(source, { platform: "desktop" });
      return {
        path,
        name: path.split("/").pop(),
        isolated: true,
        ...(remote ? { remote: true } : {}),
        trust: source.trust ?? (remote ? "remote" : "offline-archive"),
        readonly: true,
        ...(source.buildContext ? { buildContext: source.buildContext } : {}),
        ...(source.rulesVersion ? { rulesVersion: source.rulesVersion } : {}),
      };
    }
    return file(source?.physicalPathOf?.(path) ?? path);
  },
  // the menu bar as the page plans it, in the language shown (native-menu.js): the app only draws it
  setMenu: (plan) => invoke("set_menu", { plan }),
  startMinimal: () => invoke("initial_minimal"),
  setMinimal: (on) => { invoke("set_minimal_menu", { on }).catch((error) => console.warn(error)); },
  // the languages the app was built with, from i18n/ (apps/desktop/build.rs)
  uiLanguages: () => invoke("ui_languages"),
  uiCatalog: language => invoke("ui_catalog", { language }),
  // the core's parse formats, and the one it detects for a file the document shown does not read
  formats: () => invoke("formats"),
  detectFormat: (path) => invoke("detect_format", { path }),
  formatKey: (path) => caseless ? path.toLowerCase() : path,
  // Help > About (commands.js): the app's version, the core's and the commit they were built from
  async buildInfo() {
    const core = await invoke("core_build_info");
    return { viewer: await tauri.app.getVersion(), core: core.version, commit: core.commit, corePage: false };
  },
  loadSettings: (legacy) => invoke("load_settings", { legacy }),
  saveSetting: (key, value) => invoke("save_setting", { key, value }),
  async networkFetch(request) {
    await flushSettings();
    return invoke("network_fetch", { request });
  },
  networkGrant: (request) => invoke("network_grant", { request }),
  parseManifest: (request) => invoke("parse_manifest", { request }),
  mergeManifests: (request) => invoke("merge_manifests", { request }),
  detectManifest: (path) => invoke("detect_manifest", { path }),
  bundledFiles: () => invoke("bundled_files"),
  // the public packages this build bundles, found without a network (public_packages.rs)
  bundledPackages: () => invoke("public_packages"),
  async include(kind) {
    // the files as a folder's listing is given (rnl_view::folder::Listing), whose folder listed in part is said, as in every shell
    const path = choice.take();
    const listed = path === null ? await invoke("pick_pool", { kind }) : await invoke("agent_include", { kind, path });
    sayListedInPart(listed);
    return listed.files.map(libraryItem);
  },
  /** Call `handler` with the Library files of a folder dropped, which join the Library as a folder included does. */
  onInclude(handler) {
    included = handler;
  },
  pickPath: async () => choice.take() ?? (await invoke("pick_pool", { kind: "path" })).files[0] ?? null,
  // a PATH directory's files, with those of its sub-folders when it was added with them
  pathPackages: (dir, subfolders = false) => invoke("path_packages", { dir, subfolders }),
  setPool: (items, reload = false, refresh = []) => {
    poolItems = items;
    const paths = items.filter((item) => !item.builtin).map((item) => item.path);
    // PATH is searched by the app itself, folder by folder (rnl_files FsProvider), as the CLI searches it: its files are
    // not in the pool, which is searched first, every file alike; they enter the subcircuit index all the same (`paths`)
    pool = items.filter((item) => !item.builtin && !item.searchPath).map((item) => item.path);
    poolReady = poolReady.catch(() => {}).then(() => invoke("update_library", { pool: paths, reload, refresh, formats: fileFormats() }));
    return poolReady;
  },
  nativeMenu: true,
  initialSession: () => invoke("initial_session"),
  newWindow: async (session) => {
    await flushSettings();
    const isolatedEntry = isIsolatedSource(session.entry, { platform: "desktop" });
    return invoke("new_window", { session: { ...session,
      entry: sessionSource(session.entry),
      path: session.path.map(step => ({ ...step, entry: sessionSource(step.entry) })),
      pool: isolatedEntry ? [] : session.pool.map((item) => ({ path: item.path, name: item.name, source: sessionSource(item.source) ?? { path: item.path, name: item.source.name } })),
    } });
  },
  setEnabled: (id, enabled) => menuState(`enabled:${id}`, ["set_command_enabled", { id, enabled }]),
  initial: () => invoke("initial_file").then(file),
  fileAssociations: () => invoke("open_default_apps"),
  async onOpen(handler) {
    // Finder's initial file is held by Rust until initial_file/finish_startup; later Open
    // With events use the same filter, chooser and unsaved-edit flow as native drops.
    let pending = Promise.resolve();
    await tauri.event.listen('opened-files', ({payload}) => {
      pending = pending.catch(() => {}).then(async () => {
        const dropped = await invoke('dropped_files', {paths:payload});
        if (dropped.library) return include(dropped);
        // the file to open, as the page chooses it in every shell (incoming.js)
        const path = dropped.files.length ? await chooseEntry(dropped.files) : null;
        if (path) await handler(file(path));
      });
    });
    await tauri.webview.getCurrentWebview().onDragDropEvent(async ({ payload }) => {
      const blocked = openingDrop || modal() || document.body.classList.contains("busy");
      document.body.classList.toggle("dropping", !blocked && ["enter", "over"].includes(payload.type));
      if (payload.type !== "drop" || blocked) return;
      openingDrop = true;
      try {
        const dropped = await invoke("dropped_files", { paths: payload.paths });
        // a folder among them: they join the Library, as on the web
        if (dropped.library) return include(dropped);
        if (!dropped.files.length) {
          await inform({ title: m("Open"), paragraphs: [m("Drop a netlist or RNL package file ({0}).", await listedText())] });
          return;
        }
        // the file to open, as the page chooses it in every shell (incoming.js)
        const path = await chooseEntry(dropped.files);
        if (path) await handler(file(path));
      } catch (error) {
        await inform({ title: m("Open"), paragraphs: [m`The dropped files could not be opened: ${error.message || error}`] });
      } finally {
        openingDrop = false;
      }
    });
  },
  pick: async (kind) => kind === "file" ? file(choice.take() ?? await invoke("pick_file")) : null,
  agentPath: (path, kind) => invoke("agent_path", { path, kind }),
  agentChoose: choice.begin,
  agentChosen: choice.end,
  controlStart,
  controlStop,
  controlNext,
  controlDone: (id, answer) => invoke("control_done", { id, answer }),
  agentBridge: {
    status: () => invoke("agent_bridge_status"),
    start: () => invoke("agent_bridge_start"),
    stop: () => invoke("agent_bridge_stop"),
    rotate: () => invoke("agent_bridge_rotate"),
  },
  // a library read in place (library-open.js): the folder chosen for File > Open Library Folder and its JSON files,
  // and a manifest among the files opened, told by its content (units.rs)
  async pickLibrary() {
    const folder = await invoke("pick_library");
    if (!folder) return null;
    const read = async (path) => new TextDecoder().decode(new Uint8Array(await invoke("read_bytes", { path })));
    const manifests = folder.manifests.map(({ path, size }) => ({ path, name: path.slice(folder.root.length + 1), size, read: () => read(path) }));
    return { root: folder.root, manifests, sourceFor: file };
  },
  async libraryManifest(path) {
    // A manifest can name other directories and entries. The person can still open it in the window.
    if (choice.active) return null;
    const text = await invoke("library_manifest", { path });
    return text === null ? null : { text, sourceFor: file };
  },
  /**
   * What the page reads a document file by file with (file-reading.js, shell.js `Reader`): the files of `source`, with
   * `edits` over them, the file pool, PATH and the Library, as the app reads them.
   */
  async reader(source, edits, { progress, bind = null, constraints = false, background = false } = {}) {
    await flushSettings();
    await poolReady;
    const args = readingArgs(source, edits);
    const core = await (readingCore ??= invoke("reading_core"));
    const localFallbackPool = poolItems
      .filter((item) => !item.builtin && !item.opened && !item.searchPath)
      .map((item) => item.path);
    const explicitPool = args.remote
      ? (args.context?.pool ?? null)
      : [...new Set([...(args.context?.pool ?? []), ...localFallbackPool])];
    const rulesVersion = source?.rulesVersion ?? await effectiveRulesVersion({
      ...(args.context ?? {}),
      pool: explicitPool,
      paths: args.remote ? [] : load("search-paths", []),
      bindings: args.bindings ?? args.unit?.bindings ?? null,
      leaves: args.leaves ?? args.unit?.leaves ?? null,
      formats: args.formats,
      autoInclude: args.autoInclude,
      includeStd: args.includeStd,
      ignoreCircuit: args.ignoreCircuit === true,
      trust: args.remote ? "remote" : (source?.trust ?? "local"),
    });
    const requestId = progress ? crypto.randomUUID() : null;
    let unlisten = null;
    const listening = async () => {
      if (progress && !unlisten) unlisten = await tauri.event.listen("load-stage", ({ payload }) => { if (payload.id === requestId) progress(payload.stage); });
    };
    const hashes = new Map();
    let drawn = null;
    // the texts of the other files, which the reading of one leaves out, for the netlist pane: those the reading of
    // this open left out are those it was read from, which the app kept for it (reading.rs `KeptTexts`)
    const textsLoaded = new WeakSet();
    const loadTexts = async (target) => {
      if (textsLoaded.has(target)) return;
      const missing = target.files.filter((f) => !f.text);
      if (!missing.length) {
        textsLoaded.add(target);
        return;
      }
      const got = await invoke("file_texts", { source: args, paths: missing.map((f) => f.path), requestId });
      if (Array.isArray(got)) {
        missing.forEach((f, k) => { f.text = got[k] ?? ""; });
        textsLoaded.add(target);
      }
    };
    progress?.("reading");
    return {
      core,
      entry: source.text === undefined ? source.path.replaceAll("\\", "/") : `/${source.name}`,
      options: {
        autoInclude: args.autoInclude,
        includeStd: args.includeStd,
        formats: args.formats,
        ...(explicitPool?.length ? { pool: explicitPool } : {}),
        ...(args.unit ? { unit: args.unit } : {}),
        ...(args.bindings !== undefined ? { bindings: args.bindings } : {}),
        ...(args.leaves !== undefined ? { leaves: args.leaves } : {}),
        ...(args.context ? { context: args.context } : {}),
        ...(args.remote ? { remote: true } : {}),
        trust: args.remote ? "remote" : (source?.trust ?? "local"),
        rulesVersion,
        ...circuitArgs(),
      },
      async hashes(paths) {
        const wanted = [...new Set(paths.filter((p) => !hashes.has(p)))];
        if (wanted.length) {
          const got = await invoke("file_hashes", { source: args, paths: wanted });
          wanted.forEach((p, k) => hashes.set(p, got[k] ?? null));
        }
        return new Map(paths.map((p) => [p, hashes.get(p)]));
      },
      // the outline of a document to show is made on the core thread, through its reading cache, as the reading that
      // follows it is (reading.rs); preloading's beside it
      async outline() {
        await listening();
        return invoke("read_outline", { source: args, cache: !background, requestId });
      },
      // a reading kept, of the document to show, may answer without the texts, the spans and the geometry hints, which
      // `restOf` gets from what the core thread's reading cache kept of it: the page draws before they come (reading.rs)
      restLater: !background,
      async readFile(file, keep, later = false) {
        await listening();
        const result = await invoke("read_file", { source: args, file, keep, later: !!(keep && later), bind, constraints, requestId });
        if (keep) drawn = ++kept;
        return result;
      },
      async restOf(file) {
        try { return await invoke("read_rest", { source: args, file, bind, constraints }); }
        catch (e) { if (String(e) === "not kept") return null; throw e; }
      },
      texts: loadTexts,
      symbols: (file) => invoke("file_symbols", { source: args, file }),
      finish(doc) {
        unlisten?.();
        if (doc) readOf.set(doc, { args, file: doc.file, bind, constraints, drawn, texts: loadTexts });
      },
    };
  },
  /** The Document `doc` is shown: its drawings are asked for (unplacedDrawings). */
  commitBuild(doc) {
    const read = readOf.get(doc);
    if (!read) return;
    shownRead = read;
  },
  /** The window's title, as the page writes it (window-title.js). */
  setTitle(title) {
    invoke("set_title", { title }).catch(() => {});
  },
  /** The stamps of the Library now (file-results.js libraryStamps), once what it is given is read. */
  async libraryStamps() {
    await poolReady.catch(() => {});
    if (stamps?.items !== poolItems) {
      const items = poolItems;
      const hashes = await invoke("library_hashes");
      stamps = { items, stamps: libraryStamps(items.filter((i) => !i.builtin).map((i) => ({ path: i.path, opened: !!i.opened })), async (p) => hashes[p] ?? null) };
    }
    return stamps.stamps;
  },
  // the drawings of the objects listed without a position, which the app keeps from the reading shown: one given from
  // the readings kept, or one another reading has taken the place of, is read again first, with its drawings
  async unplacedDrawings(level, items, names) {
    const read = shownRead;
    if (read && read.drawn !== kept) {
      await invoke("read_file", { source: read.args, file: read.file, keep: true, bind: read.bind, constraints: read.constraints });
      read.drawn = ++kept;
    }
    return invoke("unplaced_drawings", { level, items, names });
  },
  setCheck(id, checked) {
    menuState(`check:${id}`, ["set_view_check", { id, checked }]);
  },
  onCommand(handler) {
    tauri.event.listen("menu", (e) => handler(e.payload));
  },
  // the version Tauri has from tauri.conf.json, which the installers carry too
  version: () => tauri.app.getVersion(),
  // the opener plugin, which the app's capability allows repository pages and the exact public package page
  browse: (url) => invoke("plugin:opener|open_url", { url }),
  // the Solve menu (decision 0010): solved natively on a thread of the app's, nothing written;
  // reuses readingArgs() so remote isolation, Format 3 context, bindings, and leaves stay aligned.
  solve: async (source, settings, edits) => {
    await flushSettings();
    await poolReady;
    const args = readingArgs(entrySource(source), edits);
    const { ignoreCircuit: _, ...solveArgs } = args;
    const answer = await invoke("solve_preview", { ...solveArgs, settings });
    if (answer?.document) {
      readOf.set(answer.document, {
        args,
        file: typeof answer.document.file === "string" ? answer.document.file : null,
      });
    }
    return answer;
  },
  // the solver's table of settings, which Solve > Settings draws its dialog from, and what it says of settings given
  // as named parameters (`rnl solve --check --json`)
  solverTable: () => invoke("solver_table"),
  checkSettings: (config) => invoke("check_solver_settings", { config }),
  cancelSolve() {
    invoke("cancel_solve").catch(() => {});
  },
  async saveSolved(encoding) {
    const to = choice.take();
    if (to === null) return invoke("save_solved_copy", { encoding });
    let saved = await invoke("agent_save_solved", { to, encoding, overwrite: false });
    if (saved.exists) {
      if (!choice.replaces(saved.exists)) return null;
      saved = await invoke("agent_save_solved", { to, encoding, overwrite: true });
    }
    return saved;
  },
  onSolveProgress(handler) {
    tauri.event.listen("solve-progress", (e) => handler(e.payload));
  },
  // decision 0011: the files changed, written where they were read, and the netlist saved as another file
  // a file that is not what was read, because another program changed it, is not written: its name comes back
  async save(source, files, overwrite, encoding) {
    const entry = source?.diskPath || source?.path;
    const mapped = source?.physicalPathOf
      ? files.map((f) => {
          const disk = source.physicalPathOf(f.path);
          if (!disk) throw new Error(`${f.name} is not backed by a writable local file.`);
          const bufKey = physicalKeyOfBuffer(f.path);
          if (bufKey && bufKey.startsWith("local:")) {
            const targetKey = `local:${normalizePhysicalPath(disk)}`;
            if (bufKey !== targetKey) {
              throw new Error(`${f.name} no longer matches its original physical file and was not saved.`);
            }
          }
          return { ...f, path: disk };
        })
      : files;
    const saved = await invoke("save_files", { entry, files: mapped, overwrite: overwrite === true, encoding });
    if (saved.readOnly) return { readOnly: true };
    return saved.changed.length > 0 ? { changed: saved.changed } : { written: saved.written };
  },
  // Called only for a save that needs the implicit dependency. Use its entry snapshot,
  // not the currently viewed include or the preference at the end of the asynchronous save.
  async prepareSave({ source, file, edits }) {
    await flushSettings();
    await poolReady;
    return invoke("prepare_save", { source: readingArgs(source, { ...edits, [file.path]: file.text }, true) });
  },
  // one change to the comment records of a file of the document (comment-files.js writeComment): the core writes it into
  // the file's text, read as the readings read it, with the edits over the files (comments.rs); the page writes it. A
  // refusal is an Error with the kind's code and name, as the WebAssembly core gives it (client.js).
  async editComments({ source, file, op, stamp, edits }) {
    await flushSettings();
    await poolReady;
    const args = readingArgs(source, edits);
    return invoke("edit_comments", { source: args, file, op, stamp }).catch((e) => { throw editError(e); });
  },
  commentFile: (source, dialect) => invoke("comment_file", { source, dialect }).catch((e) => { throw editError(e); }),
  // a new comment file beside the netlist shown (comment-files.js), never over a file there
  createFile: (source, path, text) => {
    const physical = source?.physicalPathOf ? source.physicalPathOf(path) : path;
    if (!physical) return Promise.reject(new Error("This file is not backed by a writable local folder."));
    return invoke("create_comment_file", { path: physical, text }).catch((e) => { throw new Error(String(e)); });
  },
  // the comment files beside a netlist (comment-files.js): the names of its folder that end in .comment.rnl, and
  // whether one includes the netlist beside it, as the core reads it alone (comments.rs)
  commentNames: (source, path) => {
    const physical = source?.physicalPathOf ? source.physicalPathOf(path) : path;
    if (!physical) return Promise.resolve({ names: [], caseless: false });
    return invoke("comment_names", { dir: physical.slice(0, physical.lastIndexOf("/")) || "/" });
  },
  async commentTargets(path, text, format) {
    const outline = await invoke("project_outline", {
      entry: path, workspace: { files: { [path]: text } }, formats: format ? { [path]: format } : {}, includeStd: null,
    });
    return outline.missing;
  },
  projectOutline(read, { autoInclude, includeStd }) {
    const workspace = read.buildContext
      ? { ...read.buildContext, files: read.files, pool: read.pool, auto_include: autoInclude }
      : { files: read.files, pool: read.pool, auto_include: autoInclude };
    const bindings = read.buildContext?.bindings ?? null;
    const leaves = read.buildContext?.leaves ?? null;
    return invoke("project_outline", {
      entry: read.entry, workspace, formats: read.formats, includeStd, bindings, leaves,
    });
  },
  confirmCommentFile: (source, candidate, netlist, format) => {
    const physicalNetlist = source?.physicalPathOf ? source.physicalPathOf(netlist) : netlist;
    const physicalCandidate = source?.physicalPathOf ? source.physicalPathOf(candidate) : candidate;
    if (!physicalNetlist || !physicalCandidate) return Promise.resolve(false);
    return invoke("confirm_comment_file", { candidate: physicalCandidate, source: physicalNetlist, format: format ?? null });
  },
  async saveAs(source, saved, encoding, { newOnly = false } = {}) {
    const to = newOnly ? null : choice.take();
    const baseEntry = source?.diskPath || source?.path || null;
    if (to === null) {
      return file(await invoke("save_file_as", { entry: baseEntry, name: saved.name, text: saved.text, encoding, newOnly }));
    }
    return file(await agentWrite((overwrite) =>
      invoke("agent_save_as", { source: baseEntry, to, text: saved.text, encoding, overwrite })));
  },
  setDirty(dirty) {
    dirtyFiles = dirty;
    syncCloseGuard();
  },
  // a file of the document shown that changed on disk (disk-changes.js): the app looks at those the page gives it
  watchFiles(paths) {
    invoke("watch_files", { paths }).catch(() => {});
  },
  watchCommentFolder: (path) => invoke("watch_comment_folder", { folder: path?.slice(0, path.lastIndexOf("/") + 1) || null }),
  fileChanges: (since) => invoke("file_changes", { since }),
  async commentSummary(shown, filter = {}, preview = false) {
    await flushSettings();
    await poolReady;
    const read = shown && readOf.get(shown);
    const source = currentSource();
    const isPreview = preview === true;
    const previewInfo = isPreview && isPreviewDoc(shown) ? previewExport() : null;
    const baseArgs = read?.args ?? (source ? readingArgs(entrySource(source), changes(true)) : null);
    if (!baseArgs) {
      throw new Error("This document was not loaded in this window. Reopen the file and try again.");
    }
    if (read?.texts && Array.isArray(shown?.files)
        && shown.files.some((f) => typeof f?.path === "string" && !f.path.startsWith("<") && f.text === "")) {
      await read.texts(shown);
    }
    // Pin the displayed file texts in edits so external disk changes cannot mix with the shown comments.
    // Explicit unsaved edits keep priority; in preview mode edits sit beneath solves.written() and previewFiles.
    let pinned = null;
    if (Array.isArray(shown?.files)) {
      for (const f of shown.files) {
        if (typeof f?.path !== "string" || f.path.startsWith("<") || typeof f.text !== "string") continue;
        if (isPreview && typeof shown?.file === "string" && f.path !== shown.file && f.text === "") continue;
        (pinned ??= {})[f.path] = f.text;
      }
    }
    const edits = pinned ? { ...pinned, ...(baseArgs.edits ?? {}) } : baseArgs.edits;
    const { with_marks, with_context, ...restFilter } = filter && typeof filter === "object" ? filter : {};
    const options = with_marks !== undefined || with_context !== undefined
      ? {
          ...(with_marks !== undefined ? { with_marks } : {}),
          ...(with_context !== undefined ? { with_context } : {}),
        }
      : null;
    const file = isPreview
      ? (previewInfo ? previewInfo.file : (typeof shown?.file === "string" ? shown.file : (read?.file ?? null)))
      : (read?.file ?? (typeof shown?.file === "string" ? shown.file : (source?.view ?? null)));
    const previewFiles = isPreview && previewInfo?.written ? previewInfo.written : null;
    return invoke("comment_summary", {
      ...baseArgs,
      edits,
      filter: restFilter,
      ...(options ? { options } : {}),
      preview: isPreview,
      ...(previewFiles ? { previewFiles } : {}),
      file,
    });
  },
  // File > Export Image: the core draws the level again, with the overlays, from what the document shown was built from
  // (a solve's preview: from the files the solve wrote)
  exportSvg: async ({ level, title, overlays, comments, source, edits, preview, previewFile, previewFiles }) => {
    await flushSettings();
    await poolReady;
    return invoke("export_svg", {
      ...readingArgs(source, edits),
      level,
      title,
      overlays,
      ...(comments ? { comments } : {}),
      preview: preview === true,
      ...(previewFiles ? { previewFiles } : {}),
      file: preview === true ? (previewFile ?? null) : (source.view ?? null),
    });
  },
  async saveImage(name, blob, kind) {
    const to = choice.take();
    const bytes = new Uint8Array(await blob.arrayBuffer());
    return to === null ? invoke("save_image", bytes, { headers: { name: encodeURIComponent(name), kind } }) : writeAgentBytes(to, bytes);
  },
  // projects (project.js): the page makes and reads the archive; the app asks where, and reads and writes the bytes
  readFile: async (path) => new Uint8Array(await invoke("read_bytes", { path })),
  /** `text` as bytes in the encoding of the file at `path`, as Save writes it (project.js, for an edited file). */
  encodeLike: async (path, text) => new Uint8Array(await invoke("encode_like", { path, text })),
  async saveProject(name, build) {
    const to = choice.take();
    if (to !== null) {
      const path = await writeAgentBytes(to, new Uint8Array(await (await build()).arrayBuffer()));
      if (path) lastProject = path;
      return path || false;
    }
    const path = await invoke("pick_project_save", { name, last: lastProject });
    if (!path) return false;
    // (the app writes the archive where its dialog was answered, and nowhere else)
    await invoke("write_project_archive", new Uint8Array(await (await build()).arrayBuffer()));
    lastProject = path;
    return path;
  },
  async pickProject() {
    const path = await invoke("pick_project");
    if (!path) return null;
    return { name: path.split(/[\\/]/).pop(), path, bytes: new Uint8Array(await invoke("read_bytes", { path })) };
  },
  /** The folder to open a project in, which the user chooses; files of the project already there are replaced only when the user says. */
  async projectRoot(picked, manifest, _archive, extractPaths = null) {
    const folder = await invoke("pick_project_folder", { near: picked.path });
    if (!folder) return null;
    const manifestPaths = Array.isArray(extractPaths)
      ? extractPaths
      : Array.isArray(manifest.files)
        ? manifest.files.map((f) => f.path)
        : Object.entries(manifest.files || {}).map(([lp, f]) => f?.member ?? lp);
    const existing = await invoke("existing_files", { paths: manifestPaths });
    if (existing.length) {
      const shown = existing.slice(0, 5).join(", ") + (existing.length > 5 ? m`, and ${existing.length - 5} more` : "");
      const choice = await decide({ title: m("Open Project"), paragraphs: [m`The folder already has files of this project: ${shown}.`, m("Replace them?")], action: tr("Replace") });
      if (choice !== "Replace") return null;
    }
    projectFolder = `${folder.replace(/\\/g, "/").replace(/\/$/, "")}/`;
    return projectFolder;
  },
  /** Write a project read into its folder: its entry, and its pool as Library files. */
  async projectSource(read, picked) {
    for (const [path, bytes] of Object.entries(read.bytes)) {
      if (!projectFolder || !path.startsWith(projectFolder)) throw new Error(`${path} is not in the folder chosen for the project.`);
      await writeProjectFile(path.slice(projectFolder.length), bytes);
    }
    lastProject = picked.path;
    return { source: file(read.entry), sourceFor: file, items: read.pool.map((path) => ({ path, name: path, source: file(path) })) };
  },
  onCloseRequested(handler) {
    window.addEventListener("sketch-changed", syncCloseGuard);
    tauri.event.listen("close-requested", async () => {
      if (hasSketchDrafts() && !await offer({
        title: m("Discard unfinished sketches?"), paragraphs: [], action: m("Discard"),
      })) return;
      handler();
    });
  },
  quit() {
    invoke("quit").catch(() => {});
  },
};
