import { append, locale, m, setAttr, setText, tr, uiLanguages } from "./i18n.js";
// The Library: session files, one temporary source, ordered desktop PATH groups and built-ins.
import { includeStd, setIncludeStd } from "./standard-package.js";
import { solving, previewing } from "./solve.js";
import { inform, modal, offer } from "./dialog.js";
import { setCheck } from "./commands.js";
import { changes, dirtyByPhysicalKey, dirtyPaths, rebaseSource, restoreBuffers, snapshotBuffers, unappliedPaths } from "./edits.js";
import { closeDocument, currentSource, isLoading, openSource } from "./open.js";
import { showPane } from "./panels.js";
import { shell } from "./shell.js";
import { navigate } from "./navigation.js";
import { $, load, save, settingsPath } from "./util.js";
import { showManifestBar } from "./manifest-bar.js";
import { displayFollows } from "./display.js";
import { chooseFormat, chosenFormat, formatInfo, formatList, formatSource, formatTitle, setFormatList, snapshotFormats } from "./formats.js";
import { sourcePath } from "./source-path.js";
import { entrySource, workspaceId } from "./visit-source.js";
import { libraryKey, manifestPath, unitOf, unitSource } from "./units.js";
import { chooseLibraryEntry } from "./library-open.js";
import { bindings, doc as shownDoc } from "./state.js";
import { NetworkFetchError, formatNetworkFailureParagraphs, isIsolatedSource, isRemoteSource } from "./network.js";
import { parseIncludeDirective } from "./text-lines.js";
import {
  SESSION_MOUNT_ID,
  isRemoteTrust,
  logicalPathFromWorkspace,
  mountDisplayName,
  mountStore,
  normalizeIncludeKey,
  normalizeLogicalPath,
  pathBasename,
  physicalDisplayOf,
  physicalKeyOf,
  summarizeRules,
  trustLabel,
  workspacePathOf,
} from "./library-mounts.js";
import {
  applyPlainSessionOverrides,
  chooseMountEntry,
  mergeManifestsViaRust,
  openMountEntry,
  parseManifestViaRust,
  rebuildActiveMount,
  setSessionContextProviders,
} from "./manifest-engine.js";
import { openDissolveDialog, openManifestEditorDialog } from "./library-dialogs.js";

let items = [];
let bundledPackages = []; // the desktop's bundled public packages: { name, version, kind, path }
let temporary = null;
let currentPath = null;
let changing = false;
let mountSubscribed = false;
export const isLibraryChanging = () => changing;
let scanVersion = 0;
const expanded = new Map([["files", true], ["manifests", true]]); // session only; never written to settings
const expandedRules = new Set(); // open state of per-mount `<details class="lib-rules-summary">` across re-renders
let scanned = new Map();
let libraryErrors = [];
const refreshPaths = new Set();
// the files of the external manifest opened last (?manifest=): they stay listed, read only, while the page is open
let external = null;
// the host files of the document shown, by Library path: the format each is read in and the one it
// would be without the user's choice (SourceFile.format, default_format); its includes, after the first
let shownFormats = new Map();
let shownIncludes = [];
// the default formats of Library files that the document shown does not read, as the shell detects them
const detected = new Map();
// visual-only file ordering for loose Session files (never alters `items` resolution order)
let sessionVisualOrder = [];
let sessionOrderMode = "manifest";
// currently inspected item for the bottom lightweight read-only details card (`#library-details`)
let inspected = null;
// active pointer-drag state & metadata for cross-browser/WebView2 reordering (L2 headers, L3 PATH groups, file rows)
let dragState = null;
const dragMeta = new WeakMap();
let suppressDragClick = false;
let canceledDragPointerId = null;
// active floating dropdown menu (library `⋯`, Reset Order, or attached dependency context menu)
let activeLibMenu = null;

function closeLibMenu() {
  activeLibMenu?.remove();
  activeLibMenu = null;
}
document.addEventListener("pointerdown", (e) => {
  if (activeLibMenu && !activeLibMenu.contains(e.target)) closeLibMenu();
}, true);
document.addEventListener("keydown", (e) => {
  if (activeLibMenu && e.key === "Escape") {
    closeLibMenu();
    e.stopPropagation();
  }
}, true);
window.addEventListener("blur", closeLibMenu);
window.addEventListener("resize", closeLibMenu);

function openFloatingMenu(anchor, entries, { x = null, y = null, className = "context-menu lib-action-menu" } = {}) {
  closeLibMenu();
  const menu = document.createElement("div");
  menu.className = className;
  menu.setAttribute("role", "menu");
  for (const entry of entries) {
    if (entry === "-") {
      const sep = document.createElement("div");
      sep.className = "lib-menu-sep";
      sep.setAttribute("role", "separator");
      menu.append(sep);
      continue;
    }
    const item = document.createElement("button");
    item.type = "button";
    item.className = "context-item";
    if (entry.danger) item.classList.add("danger");
    if (entry.action) item.dataset.action = entry.action;
    item.setAttribute("role", "menuitem");
    if (entry.disabled) item.disabled = true;
    if (entry.title) setAttr(item, "title", entry.title);
    setText(item, entry.label);
    item.addEventListener("click", () => {
      closeLibMenu();
      entry.run?.();
    });
    menu.append(item);
  }
  document.body.append(menu);
  activeLibMenu = menu;
  const { width, height } = menu.getBoundingClientRect();
  let left = x;
  let top = y;
  if (left === null || top === null) {
    const rect = anchor.getBoundingClientRect();
    left = Math.min(rect.right - width, window.innerWidth - width - 4);
    top = rect.bottom + 2;
    if (top + height > window.innerHeight - 4) top = Math.max(4, rect.top - height - 2);
  }
  menu.style.left = `${Math.max(4, Math.min(left, window.innerWidth - width - 4))}px`;
  menu.style.top = `${Math.max(4, Math.min(top, window.innerHeight - height - 4))}px`;
  menu.querySelector("button:not(:disabled)")?.focus();
  return menu;
}

/** Match an `IncludeRule` against an optional written `section` (exact match beats `"*"`). */
function matchIncludeRule(rule, section) {
  if (!rule || typeof rule !== "object") return null;
  if (rule.kind === "direct") return { to: rule.to, section: rule.section };
  if (rule.kind === "sections" && rule.sections) {
    if (section && Object.hasOwn(rule.sections, section)) return rule.sections[section];
    if (Object.hasOwn(rule.sections, "*")) return rule.sections["*"];
  }
  return null;
}

/** Join a directory and relative include path cleanly with `/` normalization. */
function joinIncludePath(baseDir, rawTarget) {
  const cleanTarget = String(rawTarget || "").replaceAll("\\", "/");
  if (cleanTarget.startsWith("/") || /^[A-Za-z]:\//.test(cleanTarget)) {
    return filePath(cleanTarget);
  }
  const base = String(baseDir || "").replaceAll("\\", "/").replace(/\/+$/, "");
  const parts = `${base}/${cleanTarget}`.split("/");
  const lead = base.startsWith("/") ? "/" : "";
  const out = [];
  for (const part of parts) {
    if (!part || part === ".") continue;
    if (part === ".." && out.length && out.at(-1) !== "..") out.pop();
    else out.push(part);
  }
  return filePath(`${lead}${out.join("/")}`);
}

/** Determine how `doc.files[entry.index]` was actually resolved for attached dependency origin badges. */
function includeOriginOf(doc, entry) {
  if (!doc || !doc.files?.[entry.index]) {
    return { kind: "relative", label: tr("relative"), matchKey: null, fromPath: null, effectiveSection: undefined };
  }
  const src = currentSource();
  const rootSrc = entrySource(src);
  const mountId = rootSrc?.mountId ?? SESSION_MOUNT_ID;
  const mount = mountStore.getMount(mountId);
  // Find explicit include directive linking to `entry.index`.
  let linker = null;
  for (let f = 0; f < doc.files.length; f++) {
    const link = (doc.files[f].includes || []).find((i) => i.file === entry.index);
    if (link) {
      linker = { fileIndex: f, line: link.line, file: doc.files[f] };
      break;
    }
  }
  if (!linker) {
    return { kind: "auto-include", label: tr("Auto Include"), matchKey: null, fromPath: null, effectiveSection: undefined };
  }
  const parsed = parseIncludeDirective((linker.file.text || "").split(/\r?\n/), linker.line - 1);
  const matchKey = parsed ? normalizeIncludeKey(parsed.target) : null;
  const writtenSection = parsed?.section ?? undefined;
  const fromWs = filePath(sourcePath(doc, linker.file).replace(/^\/?<pool>(?=\/)/, ""));
  const fromLp = (rootSrc?.mountId && mount ? logicalPathFromWorkspace(mount, fromWs) : null)
    ?? normalizeLogicalPath(fromWs.replace(/^\//, ""));
  const resolvedPath = filePath(entry.path);
  const resolveRuleTarget = (rawTo) => {
    if (!rawTo) return "";
    if (rawTo.startsWith("/") || /^[A-Za-z]:\//.test(rawTo)) return filePath(rawTo);
    return mount ? filePath(workspacePathOf(mount, rawTo)) : filePath(`/${rawTo}`);
  };

  // 1. Check actual matching redirect rules (session override -> file rule -> scope rule)
  // verifying BOTH section match AND that the resolved target matches `entry.path`.
  if (matchKey) {
    const overrides = mountStore.getFileOverrides(mountId, fromLp);
    const ovrHit = matchIncludeRule(overrides?.include?.[matchKey], parsed?.section ?? null);
    if (ovrHit && resolveRuleTarget(ovrHit.to) === resolvedPath) {
      const effectiveSection = ovrHit.section === undefined ? writtenSection : ovrHit.section;
      return { kind: "redirect", label: tr("redirect"), matchKey, fromPath: fromLp, pinned: true, effectiveSection };
    }
    const ctxRedirects = rootSrc?.buildContext?.include_redirects;
    const ctxHit = matchIncludeRule(ctxRedirects?.[fromWs]?.[matchKey], parsed?.section ?? null)
      ?? matchIncludeRule(ctxRedirects?.[""]?.[matchKey], parsed?.section ?? null);
    if (ctxHit && resolveRuleTarget(ctxHit.to) === resolvedPath) {
      const effectiveSection = ctxHit.section === undefined ? writtenSection : ctxHit.section;
      return { kind: "redirect", label: tr("redirect"), matchKey, fromPath: fromLp, pinned: false, effectiveSection };
    }
  }

  // 2. Check direct relative resolution (respecting `base_dirs` when present).
  if (parsed?.target) {
    const baseDir = rootSrc?.buildContext?.base_dirs?.[fromWs]
      ?? fromWs.slice(0, fromWs.lastIndexOf("/"));
    if (joinIncludePath(baseDir, parsed.target) === resolvedPath) {
      return { kind: "relative", label: tr("relative"), matchKey, fromPath: fromLp, pinned: false, effectiveSection: writtenSection };
    }
  }

  // 3. Check per-file / scope PATHs and L3 global PATH directories.
  const ctxPaths = [
    ...(rootSrc?.buildContext?.file_paths?.[fromWs] || []),
    ...(rootSrc?.buildContext?.scope_paths || []),
  ];
  for (const p of ctxPaths) {
    if (Array.isArray(p.for) && p.for.length && !p.for.includes("include")) continue;
    const dir = filePath(p.path || "").replace(/\/+$/, "");
    if (!dir) continue;
    if (resolvedPath.startsWith(`${dir}/`)) {
      const rel = resolvedPath.slice(dir.length + 1);
      if (p.subfolders || !rel.includes("/")) {
        return { kind: "path", label: "PATH", matchKey, fromPath: fromLp, pinned: false, effectiveSection: writtenSection };
      }
    }
  }
  for (const found of scanned.values()) {
    if (found?.files?.some((p) => filePath(p) === resolvedPath)) {
      return { kind: "path", label: "PATH", matchKey, fromPath: fromLp, pinned: false, effectiveSection: writtenSection };
    }
  }
  return { kind: "relative", label: tr("relative"), matchKey, fromPath: fromLp, pinned: false, effectiveSection: writtenSection };
}

const countPaths = (n) => (n === 1 ? m("1 path") : m`${n} paths`);
const countRedirects = (n) => (n === 1 ? m("1 redirect") : m`${n} redirects`);
const joinDot = (parts) => parts.reduce((acc, part) => m`${acc} · ${part}`);
function mountFileRulesSummary(rules, hasOverride) {
  const parts = [countPaths(rules.pathCount), countRedirects(rules.redirectCount)];
  if (hasOverride) parts.push(m("session override"));
  return joinDot(parts);
}

/** Update the lightweight read-only details card at the bottom of `#pane-files`. */
function renderDetailsCard() {
  const card = $("library-details");
  if (!card) return;
  let info = inspected;
  if (info?.mountId) {
    const mount = mountStore.getMount(info.mountId);
    if (!mount) {
      inspected = null;
      info = null;
    } else if (info.kind === "mount-library") {
      info = {
        ...info,
        title: mountDisplayName(mount, locale()),
        logicalPath: mount.activeEntry || m("(library root)"),
        physicalPath: mount.base || mount.name || m("(in memory)"),
      };
    } else if (info.kind === "mount-file") {
      const entry = mount.manifest?.files?.[info.logicalPath];
      info = {
        ...info,
        scope: mount.mountId === SESSION_MOUNT_ID ? m("Session") : mountDisplayName(mount, locale()),
        physicalPath: entry ? physicalDisplayOf(entry) : info.physicalPath,
      };
    }
  }
  if (!info) {
    const src = currentSource();
    const rootSrc = src?.entrySource ?? src;
    if (rootSrc?.mountId) {
      const mount = mountStore.getMount(rootSrc.mountId);
      const lp = rootSrc.logicalPath;
      if (mount && lp && mount.manifest?.files?.[lp]) {
        const entry = mount.manifest.files[lp];
        const rules = summarizeRules(mount.manifest, mountStore.getMountOverrides(rootSrc.mountId));
        info = {
          kind: "mount-file",
          mountId: rootSrc.mountId,
          title: entry.label || pathBasename(lp),
          scope: rootSrc.mountId === SESSION_MOUNT_ID ? m("Session") : mountDisplayName(mount, locale()),
          trust: entry.trust || mount.manifest.trust || "local-user",
          logicalPath: lp,
          physicalPath: physicalDisplayOf(entry),
          rulesSummary: mountFileRulesSummary(rules, mountStore.hasOverrides(rootSrc.mountId, lp)),
        };
      }
    } else if (currentPath) {
      const activeItem = items.find((i) => i.path === currentPath && !i.builtin);
      const trust = rootSrc?.trust || (isRemoteSource(rootSrc) ? "remote" : "local-user");
      info = {
        title: activeItem?.name || pathBasename(currentPath),
        scope: m("Session"),
        trust,
        logicalPath: currentPath.replace(/^\//, ""),
        physicalPath: rootSrc?.url || currentPath,
        rulesSummary: mountStore.hasOverrides(SESSION_MOUNT_ID)
          ? m`${paths().length} global PATH · session overrides active`
          : m`${paths().length} global PATH · default resolution`,
      };
    }
  }
  if (!info) {
    card.hidden = true;
    card.replaceChildren();
    return;
  }
  card.hidden = false;
  card.replaceChildren();
  const head = document.createElement("div");
  head.className = "library-details-head";
  const titleEl = span("library-details-title", info.title);
  setAttr(titleEl, "title", info.title);
  const trustEl = span("library-details-trust", m(trustLabel(info.trust)));
  trustEl.dataset.trust = info.trust || "local-user";
  append(head, titleEl, trustEl);

  const list = document.createElement("dl");
  list.className = "library-details-list";
  const addRow = (k, v, mono = false) => {
    if (!v) return;
    const dt = document.createElement("dt");
    setText(dt, k);
    const dd = document.createElement("dd");
    if (mono) dd.className = "mono";
    setAttr(dd, "title", v);
    setText(dd, v);
    append(list, dt, dd);
  };
  addRow(m("Scope"), info.scope);
  addRow(m("Logical"), info.logicalPath, true);
  addRow(m("Physical"), info.physicalPath, true);
  addRow(m("Rules"), info.rulesSummary);
  append(card, head, list);
}

function clearDragIndicator() {
  if (dragState?.targetEl) {
    dragState.targetEl.classList.remove("drag-over-above", "drag-over-below");
    dragState.targetEl = null;
  }
}

function cancelLibDrag() {
  clearDragIndicator();
  if (dragState?.el) dragState.el.classList.remove("dragging");
  dragState = null;
}

document.addEventListener("pointerdown", () => {
  canceledDragPointerId = null;
  suppressDragClick = false;
}, true);

document.addEventListener("click", (e) => {
  if (!suppressDragClick) return;
  suppressDragClick = false;
  e.preventDefault();
  e.stopPropagation();
}, true);

window.addEventListener("pointermove", (e) => {
  const d = dragState;
  if (!d || d.pointerId !== e.pointerId) return;
  if (!d.started) {
    if (Math.hypot(e.clientX - d.startX, e.clientY - d.startY) < 6) return;
    d.started = true;
    closeLibMenu();
    d.el.classList.add("dragging");
    window.getSelection?.()?.removeAllRanges?.();
  }
  e.preventDefault();
  const container = $("library-groups");
  if (!container) return;
  const peers = [...container.querySelectorAll(".lib-draggable")].filter((node) => {
    const meta = dragMeta.get(node);
    return meta && meta.kind === d.kind && meta.groupKey === d.groupKey;
  });
  if (peers.length < 2) return;
  const listRect = container.getBoundingClientRect();
  if (e.clientX < listRect.left - 48 || e.clientX > listRect.right + 48) {
    clearDragIndicator();
    d.targetIndex = d.index;
    d.after = false;
    return;
  }
  let bestPeer = null;
  let bestDist = Infinity;
  for (const peer of peers) {
    const scope = (d.kind === "library" || d.kind === "path") ? (peer.closest(".lib-group") || peer) : peer;
    const rect = scope.getBoundingClientRect();
    const dist = e.clientY < rect.top ? rect.top - e.clientY : e.clientY > rect.bottom ? e.clientY - rect.bottom : 0;
    if (dist < bestDist) {
      bestDist = dist;
      bestPeer = peer;
      if (dist === 0) break;
    }
  }
  if (!bestPeer) return;
  const targetMeta = dragMeta.get(bestPeer);
  const headRect = bestPeer.getBoundingClientRect();
  const mid = headRect.top + headRect.height / 2;
  const after = targetMeta.index > d.index ? e.clientY >= mid : e.clientY > mid;
  if (d.targetEl && d.targetEl !== bestPeer) clearDragIndicator();
  d.targetEl = bestPeer;
  d.targetIndex = targetMeta.index;
  d.after = after;
  bestPeer.classList.toggle("drag-over-above", !after);
  bestPeer.classList.toggle("drag-over-below", after);
}, { capture: true });

window.addEventListener("pointerup", (e) => {
  if (canceledDragPointerId !== null && canceledDragPointerId === e.pointerId) {
    canceledDragPointerId = null;
    suppressDragClick = true;
    setTimeout(() => { suppressDragClick = false; }, 0);
    return;
  }
  const d = dragState;
  if (!d || d.pointerId !== e.pointerId) return;
  const { started, index: from, targetEl, targetIndex, after, onDrop } = d;
  cancelLibDrag();
  if (!started) return;
  suppressDragClick = true;
  setTimeout(() => { suppressDragClick = false; }, 0);
  if (!targetEl) return;
  const slot = after ? targetIndex + 1 : targetIndex;
  const to = slot > from ? slot - 1 : slot;
  if (to !== from) onDrop(from, to);
}, { capture: true });

window.addEventListener("pointercancel", (e) => {
  if (!dragState || dragState.pointerId !== e.pointerId) return;
  if (dragState.started) {
    canceledDragPointerId = dragState.pointerId;
    suppressDragClick = true;
  }
  cancelLibDrag();
}, { capture: true });
window.addEventListener("blur", () => {
  canceledDragPointerId = null;
  suppressDragClick = false;
  cancelLibDrag();
});
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && dragState) {
    if (dragState.started) {
      canceledDragPointerId = dragState.pointerId;
      suppressDragClick = true;
    }
    cancelLibDrag();
    e.preventDefault();
    e.stopPropagation();
  }
}, { capture: true });

/** Attach pointer-based reordering to an item (L2 header, L3 PATH header, or file row), compatible with Tauri WebView2. */
function wireDrag(el, { kind, groupKey, index, mountId, onDrop }) {
  el.classList.add("lib-draggable");
  dragMeta.set(el, { kind, groupKey, index, mountId, onDrop });
  el.addEventListener("pointerdown", (e) => {
    if (e.button !== 0 || dragState || activeLibMenu || modal()) return;
    if (e.target.closest(".lib-act, .format-chip, input, select, textarea, a")) return;
    const btn = e.target.closest("button");
    if (btn && !btn.classList.contains("lib-toggle") && !btn.classList.contains("pool-open")) return;
    dragState = {
      pointerId: e.pointerId,
      startX: e.clientX,
      startY: e.clientY,
      started: false,
      el,
      kind,
      groupKey,
      index,
      mountId,
      onDrop,
      targetEl: null,
      targetIndex: index,
      after: false,
    };
  });
}

/** Reorder L3 Global PATH directories (changes search priority, bumps effectiveRulesVersion, rereads). */
function reorderPathDirs(fromIndex, toIndex) {
  return update(async () => {
    const next = paths();
    if (fromIndex === toIndex || fromIndex < 0 || toIndex < 0 || fromIndex >= next.length || toIndex >= next.length) {
      return false;
    }
    const [moved] = next.splice(fromIndex, 1);
    next.splice(toIndex, 0, moved);
    await save("search-paths", next);
  }, true);
}

/** Reset L3 Global PATH ordering (`"name"` or `"path"`), updating search priority and rebuilding. */
function resetPathOrder(mode = "path") {
  return update(async () => {
    const current = paths();
    if (current.length < 2) return false;
    const next = current.slice().sort(
      mode === "name"
        ? (a, b) => pathBasename(a).localeCompare(pathBasename(b)) || a.localeCompare(b)
        : (a, b) => a.localeCompare(b),
    );
    if (next.every((p, i) => p === current[i])) return false;
    await save("search-paths", next);
  }, true);
}

/** Visual-only reorder of Session `Files` rows (never alters pool search order or resolution). */
function reorderSessionFiles(keys, fromIndex, toIndex) {
  if (fromIndex === toIndex || fromIndex < 0 || toIndex < 0 || fromIndex >= keys.length || toIndex >= keys.length) return;
  const next = keys.slice();
  const [moved] = next.splice(fromIndex, 1);
  next.splice(toIndex, 0, moved);
  sessionVisualOrder = next;
  sessionOrderMode = "custom";
  render();
}

function resetSessionOrder(mode, keys) {
  sessionOrderMode = mode;
  if (mode === "name") {
    sessionVisualOrder = keys.slice().sort((a, b) => pathBasename(a).localeCompare(pathBasename(b)) || a.localeCompare(b));
  } else if (mode === "path") {
    sessionVisualOrder = keys.slice().sort((a, b) => a.localeCompare(b));
  } else {
    sessionVisualOrder = [];
  }
  mountStore.resetFileOrder(SESSION_MOUNT_ID, mode);
  render();
}

// A path can have several ways to open it (plain, or with a particular unit's bindings).
// Searches and exports still take each file once, in the original path order.
const indexedItems = () => [...new Map(items.map((item) => [item.path, item])).values()];

async function syncPool(reload = false) {
  const all = indexedItems();
  const seen = new Set(all.map((i) => i.path));
  for (const { files } of scanned.values()) for (const path of files) {
    if (!seen.has(path)) { all.push({ path, searchPath: true, ...(shell.pathItem?.(path) ?? { source: { path, name: path } }) }); seen.add(path); }
  }
  // the files of an external manifest are searched as the Library's are: for bare includes, packages
  // by name and Auto Include, by any file opened; its pool first, in its order
  if (external && shell.externalFile) {
    for (const path of [...external.pool, ...Object.keys(external.files)]) {
      if (seen.has(path) || external.files[path] === undefined) continue;
      const text = external.files[path];
      all.push({ path, external: true, read: () => new File([text], path.split("/").pop()), source: shell.externalFile(external, path) });
      seen.add(path);
    }
  }
  // the folders PATH searches, in its order: those its listings name (the folders lookup searches for each)
  const searched = [...scanned].flatMap(([dir, found]) => (found.error ? [] : found.dirs ?? [dir]));
  const refresh = [...refreshPaths];
  refreshPaths.clear();
  try { libraryErrors = await shell.setPool?.(all, reload, refresh, searched) || []; }
  catch (e) { for (const path of refresh) refreshPaths.add(path); throw e; }
}

export function showIncludeStd() {
  $("include-std").checked = includeStd();
  setCheck("toggle-include-std", includeStd());
}

export async function toggleIncludeStd(value = !includeStd()) {
  const previous = includeStd();
  showIncludeStd();
  if (value === previous || changing || isLoading() || solving() || modal()) return;
  changing = true;
  try {
    if (previewing() && !await offer({
      title: m("Use Standard Package"),
      paragraphs: [m("Changing this setting closes the solve preview. Your edits will be kept.")],
      action: m("Close Preview"),
    })) return;
    await setIncludeStd(value);
    const source = currentSource();
    if (!source || !shownDoc) return;
    // Rebuild applied edits only. Keep pending drafts and their original save baselines.
    // Mounted sources must recompile their Format 3 `buildContext` so `include_std` updates when not pinned by manifest config.
    const rootSrc = entrySource(source);
    let rebuilt;
    if (rootSrc?.mountId) {
      rebuilt = await rebuildActiveMount({ keepDirty: true });
    } else {
      const bound = bindings.get(shownDoc);
      const bind = bound && { subckt: bound.subckt, params: bound.given };
      rebuilt = await openSource(source, true, changes(true), false, null, null, false,
        { oneLine: true, keepDirty: true, bind, bound });
    }
    if (!rebuilt) await setIncludeStd(previous);
  } catch (e) {
    await inform({ title: m("Use Standard Package"), paragraphs: [String(e)] });
  } finally {
    changing = false;
    showIncludeStd();
  }
}

function showAutoInclude() {
  const enabled = load("auto-include", true) === true;
  $("auto-include").checked = enabled;
  setCheck("toggle-auto-include", enabled);
}

export async function toggleAutoInclude(value = !load("auto-include", true)) {
  if (changing || isLoading()) { showAutoInclude(); return; }
  await update(async () => { await save("auto-include", value); showAutoInclude(); });
}

export const reloadLibrary = () => update(async () => {}, true, true);

/** A file of a PATH directory, as the Library searches and opens it: by the shell's source where it reads it itself (the local program's page). */
const pathItem = (path) => shell.pathItem?.(path) ?? { source: { path, name: path, library: true } };

// Native choosers/CLI arguments use Windows separators; the lookup provider lists forward slashes.
const filePath = (path) => shell.platform === "desktop" ? path.replace(/\\/g, "/") : path;

function button(label, action, title = label) {
  const b = document.createElement("button");
  b.type = "button";
  setText(b, label);
  setAttr(b, "title", title);
  setAttr(b, "aria-label", title);
  b.addEventListener("click", action);
  return b;
}

function addItems(added, refresh = true) {
  for (const item of added) {
    item.path = filePath(item.path);
    item.source.path = filePath(item.source.path || item.path);
    if (refresh) {
      refreshPaths.add(item.path);
      detected.delete(item.path);
    }
    const unit = unitOf(item.source);
    if (unit) {
      // On hosts keyed by real disk path (workspace === null), reopening the same manifest
      // creates a fresh library instance that supersedes stale opened items of the earlier one.
      const key = libraryKey(unit.library);
      items = items.filter((old) => {
        const oldUnit = !old.builtin && unitOf(old.source);
        return !oldUnit || oldUnit.library === unit.library || libraryKey(oldUnit.library) !== key;
      });
    }
    const at = items.findIndex((old) => old.path === item.path && !old.builtin && sameUnit(unitOf(old.source), unit));
    if (at < 0) { items.push(item); expanded.set(unit ? "manifests" : "files", true); }
    else items[at] = item;
  }
}

/** Keep the formats of the host files of `doc`, by their Library paths, for the format chips. */
function documentFormats(doc) {
  if (!doc) return;
  setFormatList(doc.formats);
  shownFormats = new Map();
  shownIncludes = [];
  doc.files.forEach((file, index) => {
    if (!file.format) return;
    const path = filePath(sourcePath(doc, file).replace(/^\/?<pool>(?=\/)/, ""));
    const entry = { path, name: file.name, format: file.format, auto: file.default_format, index };
    shownFormats.set(path, entry);
    if (index > 0) shownIncludes.push(entry);
  });
}

/** Each independently opened entry, including cross-file navigation, joins Files here. */
export async function sourceOpened(source, doc, add, applied = false) {
  const isolated = isIsolatedSource(source);
  if (!isolated && source?.external && source.external !== external) {
    external = source.external;
    expanded.set("external", true);
    // its files join the Library's search; the build that opened it searched them already (shells/web.js)
    syncPool().catch((e) => console.error(e));
  }
  // the bar stays while the file shown is one of the manifest's, whichever opened it, and goes with another file
  const shown = source?.path || doc?.path;
  showManifestBar(source?.external || (external && shown && (shown in external.files || external.pool.includes(shown)) ? external : null));
  // and a manifest's display settings, the same way: those of the manifest a file is one of
  displayFollows(shown && filePath(shown));
  documentFormats(doc);
  const held = source.temporary || (source.text !== undefined && !source.path && !source.readonly);
  if (held) {
    if (add) temporary = { source, name: source.name || "Pasted text" };
    // Store applied text, so discarded, unapplied editor changes cannot leak into this slot.
    if (applied && temporary?.source === source && doc?.files[0]) {
      source.text = doc.files[0].text;
      rebaseSource(doc.files[0].path, source.text);
    }
    currentPath = null;
  } else {
    const path = filePath(source.path || doc?.path || source.name);
    currentPath = path;
    // Format 3 mounted files live in their mount scope (L2 library or L1 session mount), not duplicated into loose `items`.
    if (add && !source.mountId && !source.readonly && !isolated && !items.some((i) => i.path === path && i.builtin)) {
      source.path = path;
      // (it joined the Library by being opened: the readings kept are not emptied for it, file-results.js libraryStamps)
      const item = { ...(shell.poolItem?.(source) || { path, name: source.name, source }), ...(source.library ? {} : { opened: true }) };
      // Keep Include's display name/read handle when opening its own source again.
      if (!items.some((i) => i.path === item.path && (i.source === source || (source.library && !unitOf(i.source))))) {
        // Selecting a PATH row promotes it to Files but does not change its contents. Its
        // definitions (and dependent roots) are already indexed. Include/Reload refresh them.
        addItems([item], !source.library);
        await syncPool();
      }
    }
  }
  render();
}

/** The document shown was closed: clear its active Library highlight, formats, includes and manifest bar. */
export function sourceClosed() {
  currentPath = null;
  shownFormats = new Map();
  shownIncludes = [];
  showManifestBar(null);
  displayFollows(null);
  render();
}

/**
 * Change the Library with `action`, which returns false when it changed nothing, then read the file shown again with the
 * Library as it is now, unless `reread()` says that its reading cannot change (`sameReading`). The reading again keeps
 * the view and says one line, "Reading files…", until it is done: the page goes nowhere.
 */
async function update(action, rescan = false, reload = false, valid = () => true, reread = () => true) {
  if (changing || isLoading() || !valid()) return false;
  changing = true;
  if (reload) setText($("library-status"), m("Reloading library…"));
  $("library-groups").setAttribute("aria-busy", "true");
  try {
    if (await action() === false) return false;
    if (!valid()) return false;
    if (rescan) await scanPaths(reload);
    else { await syncPool(reload); render(); }
    if (!valid()) return false;
    // Rebuild applied text without re-adding an excluded root or dropping pending edits.
    if (currentSource() && reread()) {
      if (entrySource(currentSource())?.mountId) {
        await rebuildActiveMount({ keepDirty: true });
      } else {
        await openSource(currentSource(), true, changes(true), false, null, null, false, { oneLine: true });
      }
    }
    return true;
  } catch (e) {
    render();
    await inform({ title: m("Library"), paragraphs: [String(e)] });
  } finally {
    changing = false;
    $("library-groups").setAttribute("aria-busy", "false");
  }
}

export async function includeFiles(kind) {
  if (!shell.include) return;
  const changed = await update(async () => {
    const added = await shell.include(kind);
    if (!added.length) return false;
    addItems(added);
  });
  if (changed) showPane("files", { focus: false });
}

/** Include the exact published package offered beneath a missing-package diagnostic. */
export async function includePublicPackage(pkg) {
  return includePublicPackages([pkg]);
}

/** An automatic offer adds all approved packages once, only while its document is still current. */
export async function includePublicPackages(packages, valid = () => true, signal) {
  if (!shell.includePackage) return;
  return update(async () => {
    if (!valid()) return false;
    const added = [];
    try {
      for (const pkg of packages) {
        if (!valid()) return false;
        added.push(...await shell.includePackage(pkg, signal));
      }
    } catch (error) {
      if (!valid()) return false;
      throw error;
    }
    if (!valid()) return false;
    if (!added.length) return false;
    addItems(added);
  }, false, false, valid);
}

function paths() {
  const value = load("search-paths", []);
  return Array.isArray(value) ? value.filter((p) => typeof p === "string") : [];
}

/** The PATH directories added with their sub-folders, which lookup searches too (desktop settings). */
function deepPaths() {
  const value = load("search-paths-subfolders", []);
  return new Set(Array.isArray(value) ? value.filter((p) => typeof p === "string") : []);
}

/** Keep `search-paths-subfolders` to the PATH directories `next` still has. */
async function saveDeepPaths(next, add = null) {
  const deep = [...deepPaths(), ...(add ? [add] : [])].filter((dir, i, all) => next.includes(dir) && all.indexOf(dir) === i);
  await save("search-paths-subfolders", deep);
}

/**
 * Add a PATH directory, with its sub-folders when `subfolders`; one already there gains them. The Library's buttons
 * and File > Add Folder to PATH (with Sub-folders) (desktop) add one.
 */
export const addPath = (subfolders) => update(async () => {
  const path = await shell.pickPath();
  if (!path) return false;
  const known = paths().includes(path);
  if (known && (!subfolders || deepPaths().has(path))) return false;
  const next = known ? paths() : [...paths(), path];
  if (!known) await save("search-paths", next);
  await saveDeepPaths(next, subfolders ? path : null);
}, true);

async function scanPaths(reload = false) {
  if (!shell.pathPackages) { await syncPool(reload); render(); return; }
  const version = ++scanVersion;
  const deep = deepPaths();
  const results = await Promise.all(paths().map(async (dir) => {
    try {
      // an array from a shell that lists a directory alone, or { files, truncated }
      const found = await shell.pathPackages(dir, deep.has(dir));
      return [dir, Array.isArray(found) ? { files: found } : { files: found.files, dirs: found.dirs, truncated: found.truncated }];
    }
    catch (e) { return [dir, { files: [], error: String(e) }]; }
  }));
  if (version !== scanVersion) return;
  scanned = new Map(results);
  await syncPool(reload);
  render();
}

function span(className, text) {
  const el = document.createElement("span");
  el.className = className;
  setText(el, text);
  return el;
}

/**
 * The format chip of the file at `path`: the format it is read in, muted while it reads by default and
 * solid when the user chose it, which opens the menu of the core's formats. A file that the document
 * shown does not read shows its detected default, once the shell has detected it.
 */
function formatChip(path, name, source = currentSource()) {
  const sameWorkspace = workspaceId(formatSource(source)) === workspaceId(formatSource(currentSource()));
  const shown = sameWorkspace ? shownFormats.get(path) : null;
  const chosen = chosenFormat(path, null, source);
  const auto = shown ? shown.auto : detected.get(path);
  const current = chosen && formatInfo(chosen) ? chosen : shown ? shown.format : auto;
  const chip = document.createElement("button");
  chip.type = "button";
  chip.className = "format-chip";
  chip.dataset.format = current || "";
  chip.classList.toggle("chosen", !!chosen);
  setText(chip, formatTitle(current) || "…");
  setAttr(chip, "aria-haspopup", "menu");
  setAttr(chip, "title", chosen ? m("Parse format: chosen by you") : m("Parse format: detected automatically"));
  setAttr(chip, "aria-label", m`Parse format of ${name}: ${formatTitle(current) || ""}`);
  chip.disabled = !formatList().length || (!shown && !auto);
  chip.addEventListener("click", () => formatMenu(chip, path, chosen, auto, source));
  const lazy = !shown && items.some((i) => i.path === path && i.lazy === true);
  const skipDetect = Boolean(source?.mountId || isIsolatedSource(source));
  if (!shown && !lazy && !skipDetect && !detected.has(path) && shell.detectFormat) {
    detected.set(path, undefined);
    shell.detectFormat(path).then((format) => { detected.set(path, format ?? null); render(); }, () => detected.delete(path));
  }
  return chip;
}

/** The menu of a format chip: Automatic, with the format it detects, then each format of the core. */
function formatMenu(chip, path, chosen, auto, source) {
  document.querySelector(".format-menu")?.remove();
  const menu = document.createElement("div");
  menu.className = "format-menu";
  menu.setAttribute("role", "menu");
  const close = () => { menu.remove(); document.removeEventListener("pointerdown", outside, true); };
  const outside = (e) => { if (!menu.contains(e.target) && e.target !== chip) close(); };
  const choose = (name) => {
    close();
    chip.focus();
    if ((name || undefined) === chosen) return;
    update(async () => { await chooseFormat(path, name, { source }); });
  };
  const entries = [[null, m`Automatic (${formatTitle(auto) || "?"})`], ...formatList().map((f) => [f.name, formatTitle(f.name)])];
  for (const [name, label] of entries) {
    const item = document.createElement("button");
    item.type = "button";
    item.className = "format-item";
    item.setAttribute("role", "menuitemradio");
    item.setAttribute("aria-checked", String((name || undefined) === chosen));
    item.dataset.format = name || "";
    // the check mark is drawn apart from the name, which screen readers read with aria-checked
    const check = span("format-check", (name || undefined) === chosen ? "✓" : "");
    check.setAttribute("aria-hidden", "true");
    append(item, check, span("format-label", label));
    item.addEventListener("click", () => choose(name));
    append(menu, item);
  }
  menu.addEventListener("keydown", (e) => {
    const items = [...menu.querySelectorAll(".format-item")];
    const at = items.indexOf(document.activeElement);
    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); close(); chip.focus(); }
    else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault(); e.stopPropagation();
      items[(at + (e.key === "ArrowDown" ? 1 : items.length - 1)) % items.length].focus();
    }
  });
  chip.after(menu);
  const rect = chip.getBoundingClientRect();
  menu.style.top = `${rect.bottom + 2}px`;
  menu.style.left = `${Math.max(4, rect.right - menu.offsetWidth)}px`;
  document.addEventListener("pointerdown", outside, true);
  (menu.querySelector('[aria-checked="true"]') || menu.firstElementChild).focus();
}

/**
 * A file that the netlist shown includes and that is no Library file, under the row of the file opened, with its
 * format chip: its name opens it as an include link in the text does (navigation.js), in the context of the netlist
 * that includes it where the shell reads the file shown alone; Add to Library adds it to Files as Include File would.
 */
function includeRow(entry) {
  const row = document.createElement("li");
  row.className = "pool-include"; // not a .pool-row: it counts as no Library file
  row.dataset.path = entry.path;
  const origin = includeOriginOf(shownDoc, entry);
  row.dataset.origin = origin.kind;
  const name = span("pool-include-name", entry.name);
  const open = button("", (e) => navigate({ file: entry.index, keepPane: true }, { newWindow: e.shiftKey }), entry.path);
  open.className = "pool-include-open";
  setAttr(open, "aria-label", m`Open ${entry.name}`);
  append(open, name);
  const originText = origin.label === "PATH" ? "PATH" : m(origin.label);
  const badge = span("pool-origin-badge", originText);
  badge.dataset.origin = origin.kind;
  setAttr(badge, "title", m`Resolved via ${originText}`);
  const add = button(m("Add to Library"), () => addInclude(entry), m`Add ${entry.name} to the Library`);
  add.className = "pool-include-add";
  append(row, open, badge, formatChip(entry.path, entry.name), add);

  // Right-click on attached dependency row: `Pin this reference` (or `Unpin reference`) without mutating manifest.
  row.addEventListener("contextmenu", (e) => {
    if (!origin.matchKey || !origin.fromPath) return;
    const rootSrc = entrySource(currentSource());
    const mountId = rootSrc?.mountId ?? SESSION_MOUNT_ID;
    const mount = mountStore.getMount(mountId);
    if (!mount) return;
    e.preventDefault();
    e.stopPropagation();
    const inMountTarget = rootSrc?.mountId ? logicalPathFromWorkspace(mount, entry.path) : null;
    const canPin = mountId === SESSION_MOUNT_ID || inMountTarget !== null;
    const targetValue = mountId === SESSION_MOUNT_ID
      ? (inMountTarget ? workspacePathOf(mount, inMountTarget) : entry.path)
      : inMountTarget;
    const isPinned = Boolean(mountStore.getFileOverrides(mountId, origin.fromPath)?.include?.[origin.matchKey]);
    openFloatingMenu(row, [
      {
        label: isPinned ? m`Unpin "${origin.matchKey}"` : m("Pin this reference"),
        action: isPinned ? "unpin-reference" : "pin-reference",
        disabled: !isPinned && !canPin,
        title: !isPinned && !canPin
          ? m("Cannot pin a global PATH dependency outside this mounted library.")
          : "",
        run: async () => {
          if (!isPinned && !canPin) return;
          const prevOvr = mountStore.getFileOverrides(mountId, origin.fromPath)?.include?.[origin.matchKey] ?? null;
          if (isPinned) mountStore.clearIncludeOverride(mountId, origin.fromPath, origin.matchKey);
          else mountStore.setIncludeOverride(mountId, origin.fromPath, origin.matchKey, targetValue, origin.effectiveSection);
          try {
            if (rootSrc?.mountId) {
              await rebuildActiveMount({ keepDirty: true });
            } else if (rootSrc) {
              await applyPlainSessionOverrides(currentSource());
              await openSource(currentSource(), true, changes(true), false, null, null, true, { oneLine: true, keepDirty: true });
            } else {
              render();
            }
          } catch (error) {
            if (prevOvr) mountStore.setIncludeOverride(mountId, origin.fromPath, origin.matchKey, prevOvr.to, prevOvr.section);
            else mountStore.clearIncludeOverride(mountId, origin.fromPath, origin.matchKey);
            await inform({ title: m("Library"), paragraphs: [error instanceof Error ? error.message : String(error)] });
          }
        },
      },
    ], { x: e.clientX, y: e.clientY });
  });
  return row;
}

/**
 * Add a file the netlist shown includes to Files, by the source the shell reads it from, as Include File adds one. The
 * file shown is read again only when its reading can change (`sameReading`).
 */
const addInclude = (entry) => {
  const d = shownDoc;
  return update(async () => {
    const source = d && currentSource() ? shell.sourceForFile(currentSource(), d, entry.index) : null;
    if (!source || source.readonly || items.some((i) => i.path === entry.path)) return false;
    source.path = entry.path;
    addItems([shell.poolItem?.(source) || { path: entry.path, name: source.name || entry.name, source }]);
  }, false, false, () => true, () => !sameReading(d, entry.index));
};

/**
 * Whether the reading of the document `d` is the same with its file `index`, one it reads already, in the Library. A
 * Library file changes a reading in two ways alone: a subcircuit that no file of the document defines takes its
 * definition from the Library (Auto Include), and an included file that is not found is searched for among its files.
 * So the document is read again when it has a file it did not find, or when the file writes a subcircuit of a name that
 * the document calls and does not define, such as one written inside another subcircuit; a subcircuit the file defines
 * at its top is defined already, since the document reads the file. A name that no file defines and the file does not
 * write, such as a device of a PDK, changes nothing. Names are compared without case, which reads again when in doubt.
 */
function sameReading(d, index) {
  const file = d?.files[index];
  if (!file) return false;
  const outline = d.outline;
  if ((outline ? outline.missing : d.missing ?? []).length > 0) return false;
  const lower = (name) => name.toLowerCase();
  let missing, written;
  if (outline) {
    const k = outline.files.findIndex((f) => f.path === file.path);
    if (k < 0) return false;
    missing = outline.levels.flatMap((l) => l.calls.filter((c) => c.level === null).map((c) => lower(c.master)));
    written = outline.levels.filter((l) => l.file === k && l.kind !== "file").map((l) => lower(l.title));
  } else {
    missing = d.levels.flatMap((l) => l.children.filter((c) => c.level === null).map((c) => lower(c.master)));
    written = d.levels.filter((l) => l.kind === "subckt" && l.lines?.[0] === index).map((l) => lower(l.title));
  }
  const names = new Set(missing);
  return !written.some((name) => names.has(name));
}

function sameUnit(a, b) {
  return a === b || !!(a && b && a.id === b.id && a.library === b.library);
}

/** A unit's label and entry come from the manifest alone. Even creating a source waits for a click. */
function unitRow(library, id, path, item, active) {
  const row = document.createElement("li");
  row.className = "pool-row lib-unit";
  row.dataset.path = path;
  row.dataset.unit = id;
  const label = library.label(id) || id;
  const name = path.split("/").pop();
  const open = button("", (event) => {
    navigate({ source: item?.source ?? unitSource(library, id) }, { newWindow: event.shiftKey });
  }, `${label}\n${path}`);
  open.className = "pool-open lib-unit-open";
  setAttr(open, "aria-label", m`Open ${label} · ${name}`);
  append(open, span("lib-unit-name", name), span("lib-unit-label", label));
  append(row, open);
  if (active) {
    row.classList.add("current");
    row.setAttribute("aria-current", "true");
  }
  const status = active ? m("Current") : item ? m("Opened") : m("On demand");
  append(row, span("lib-unit-state", status));
  if (item) fileActions(row, item);
  return row;
}

function manifestRow({ library, current, opened }) {
  const row = document.createElement("li");
  row.className = "lib-manifest";
  const path = manifestPath(library);
  const key = `manifest:${libraryKey(library)}`;
  const lang = uiLanguages().find((l) => l.code === locale())?.lang;
  const title = typeof library.title === "string" ? library.title : library.title?.[lang] || library.title?.en;
  const head = document.createElement("div");
  head.className = "lib-manifest-head";
  const list = document.createElement("ul");
  list.className = "pool-list lib-units";
  const toggle = button("", () => {
    expanded.set(key, list.hidden);
    showUnits();
  }, m`Show or hide circuits in ${path}`);
  toggle.className = "lib-unit-toggle";
  append(toggle, span("chevron", ""));
  const pick = button("", () => chooseLibraryEntry(library), m`Choose an entry in ${path}`);
  pick.className = "lib-manifest-pick";
  if (typeof title === "string" && title && title !== library.name) {
    const heading = span("lib-title", title);
    heading.title = title;
    append(pick, heading);
  }
  const file = span("lib-manifest-path", path);
  file.title = path;
  append(pick, file);
  if (current) {
    row.setAttribute("aria-current", "true");
    const label = library.label(current.id) || current.id;
    const unit = span("lib-current-unit", m`Current unit: ${label}`);
    unit.title = label;
    append(pick, unit);
  }
  append(pick, span("lib-choose-entry", m("Choose entry…")));
  append(head, toggle, pick, span("lib-count", String(library.units.size)));
  append(row, head, list);
  function showUnits() {
    const show = expanded.get(key) ?? !!current;
    toggle.setAttribute("aria-expanded", String(show));
    list.hidden = !show;
    if (!show || list.childElementCount) return;
    // Keep opened files (including a unit's comment file) and the current row in reach above
    // unopened units. A unit can itself be offered as an entry and also used by another unit.
    const listed = new Set();
    const add = (id, at, item) => {
      const active = current?.id === id && at === currentPath;
      const child = unitRow(library, id, at, item, active);
      if (active) list.prepend(child);
      else append(list, child);
      if (active) showIncludesAfter(child);
    };
    for (const item of opened) {
      const { id } = unitOf(item.source);
      if (library.units.has(id) && library.entryPath(id) === item.path) listed.add(id);
      add(id, item.path, item);
    }
    // Manifest order may be the order of opaque identifiers. Sort by the visible filename.
    const pending = [...library.units.values()].filter((u) => !listed.has(u.id));
    pending.sort((a, b) => a.entry.localeCompare(b.entry) || library.label(a.id).localeCompare(library.label(b.id)));
    for (const { id } of pending) add(id, library.entryPath(id), null);
  }
  showUnits();
  return row;
}

/** Whether `item` is the Library row for the document currently open. */
function isCurrentItem(item) {
  const opened = currentSource();
  if (!opened || currentPath === null) return false;
  const itemUnit = unitOf(item.source);
  const currentUnit = unitOf(opened);
  if (itemUnit || currentUnit) return sameUnit(itemUnit, currentUnit) && item.path === currentPath;
  return item.path === currentPath;
}

async function excludeItem(item) {
  if (changing || isLoading() || solving() || modal()) return false;
  if (!isCurrentItem(item)) return update(() => { items = items.filter((i) => i !== item); });
  changing = true;
  try {
    return await closeDocument({
      beforeClose: async () => {
        if (!items.includes(item)) return false;
        const previous = items;
        $("library-groups").setAttribute("aria-busy", "true");
        try {
          items = items.filter((i) => i !== item);
          await syncPool();
          return true;
        } catch (e) {
          items = previous;
          throw e;
        } finally {
          $("library-groups").setAttribute("aria-busy", "false");
        }
      },
    });
  } catch (e) {
    render();
    await inform({ title: m("Library"), paragraphs: [String(e)] });
    return false;
  } finally {
    changing = false;
  }
}

function fileActions(row, item) {
  append(row, formatChip(item.path, item.name, item.source),
    button(m("Exclude"), () => { void excludeItem(item); }, m`Exclude ${item.name}`));
}

function showIncludesAfter(row, mount = null) {
  const knownMountFiles = mount ? new Set(Object.keys(mount.manifest?.files || {}).map((lp) => workspacePathOf(mount, lp))) : null;
  const includes = shownIncludes.filter((entry) =>
    !items.some((i) => i.path === entry.path && !i.builtin)
    && (!knownMountFiles || !knownMountFiles.has(entry.path)),
  );
  row.after(...includes.map(includeRow));
}

/** Exclude an individual Format 3 file from L1 Session (dissolved or `kind: "session"`), protecting unsaved edits. */
async function excludeSessionMountFile(logicalPath) {
  if (changing || isLoading() || solving() || modal()) return false;
  const session = mountStore.getSession();
  if (!Object.hasOwn(session.manifest?.files || {}, logicalPath)) return false;
  const shown = currentSource();
  const active = entrySource(shown);
  const viewing = shown?.view && active?.mountId === SESSION_MOUNT_ID
    ? logicalPathFromWorkspace(session, sourcePath(active, { path: shown.view }))
    : null;
  const isCurrentSessionFile = active?.mountId === SESSION_MOUNT_ID
    && (active.logicalPath === logicalPath || viewing === logicalPath);

  const doRemove = async () => {
    if (!Object.hasOwn(mountStore.getSession().manifest?.files || {}, logicalPath)) return false;
    $("library-groups")?.setAttribute("aria-busy", "true");
    try {
      await mountStore.removeLogicalFile(SESSION_MOUNT_ID, logicalPath, {
        parseManifest: parseManifestViaRust,
        mergeManifests: mergeManifestsViaRust,
        origin: shell.panel ? "panel" : "local",
      });
      sessionVisualOrder = sessionVisualOrder.filter((k) => k !== `session:${logicalPath}`);
      if (inspected?.mountId === SESSION_MOUNT_ID && inspected?.logicalPath === logicalPath) {
        inspected = null;
      }
      return true;
    } finally {
      $("library-groups")?.setAttribute("aria-busy", "false");
    }
  };

  changing = true;
  let storeSnap = null;
  let bufferSnap = null;
  let orderSnap = null;
  let inspectedSnap = null;
  let plainCtxSnap = null;
  const shownBefore = currentSource();
  const rootBefore = entrySource(shownBefore);
  const rollback = () => {
    if (!storeSnap) return;
    mountStore.restore(storeSnap);
    restoreBuffers(bufferSnap);
    sessionVisualOrder = orderSnap;
    inspected = inspectedSnap;
    if (plainCtxSnap && rootBefore) {
      if (plainCtxSnap.buildContext === undefined) delete rootBefore.buildContext;
      else rootBefore.buildContext = plainCtxSnap.buildContext;
      if (plainCtxSnap.rulesVersion === undefined) delete rootBefore.rulesVersion;
      else rootBefore.rulesVersion = plainCtxSnap.rulesVersion;
    }
  };
  try {
    if (isCurrentSessionFile) {
      const closed = await closeDocument({ beforeClose: doRemove });
      if (closed) render();
      return Boolean(closed);
    }

    // Refuse excluding a non-current Session file holding unsaved edits when no remaining
    // Session file shares the same physical source.
    const dirtyMap = dirtyByPhysicalKey();
    const targetEntry = session.manifest.files[logicalPath];
    if (dirtyMap.size > 0 && targetEntry) {
      const targetPk = physicalKeyOf(targetEntry, `${SESSION_MOUNT_ID}:${logicalPath}`);
      const sharedByRemaining = Object.entries(session.manifest.files || {}).some(
        ([otherLp, otherEntry]) => otherLp !== logicalPath
          && physicalKeyOf(otherEntry, `${SESSION_MOUNT_ID}:${otherLp}`) === targetPk,
      );
      if (dirtyMap.has(targetPk) && !sharedByRemaining) {
        await inform({
          title: m("Library"),
          paragraphs: [
            m`Cannot exclude ${logicalPath}: it has unsaved edits. Save or discard edits first.`,
          ],
        });
        return false;
      }
    }

    storeSnap = mountStore.snapshot();
    bufferSnap = snapshotBuffers();
    orderSnap = sessionVisualOrder.slice();
    inspectedSnap = inspected;
    if (shownBefore && !rootBefore?.mountId) {
      plainCtxSnap = {
        buildContext: rootBefore?.buildContext ? structuredClone(rootBefore.buildContext) : undefined,
        rulesVersion: rootBefore?.rulesVersion,
      };
    }

    const removed = await doRemove();
    if (!removed) return false;
    render();
    if (shownBefore) {
      if (rootBefore?.mountId) {
        const rebuilt = await rebuildActiveMount({
          keepDirty: true,
          silentError: true,
          rejectReboundDirty: true,
        });
        if (!rebuilt) throw new Error(m`Could not rebuild after excluding ${logicalPath}.`);
      } else {
        await applyPlainSessionOverrides(shownBefore);
        const dirtySet = new Set([...dirtyPaths(), ...unappliedPaths()]);
        if (dirtySet.size > 0 && shownDoc) {
          const targetWs = workspacePathOf(session, logicalPath);
          const removedDirty = [...dirtySet].some((p) => {
            const fullWs = sourcePath(shownDoc, { path: p }).replace(/^\/?<pool>(?=\/)/, "");
            return fullWs === targetWs;
          });
          if (removedDirty) {
            throw new Error(
              m`Cannot exclude ${logicalPath}: it has unsaved edits. Save or discard edits first.`,
            );
          }
        }
        const rebuilt = await openSource(shownBefore, true, changes(true), false, null, null, false, {
          oneLine: true,
          keepDirty: true,
          silentError: true,
        });
        if (!rebuilt) throw new Error(m`Could not rebuild after excluding ${logicalPath}.`);
      }
    }
    return true;
  } catch (e) {
    rollback();
    render();
    await inform({ title: m("Library"), paragraphs: [e instanceof Error ? e.message : String(e)] });
    return false;
  } finally {
    changing = false;
  }
}

/** Report a failed mounted-file open to the user unless they explicitly chose to stay offline. */
function reportMountOpenError(error, logicalPath, entry) {
  if (error?.stayedOffline === true) return;
  const targetUrl = error?.url || (entry?.anchored_source?.kind === "remote" ? entry.anchored_source.url : "");
  const isNet = Boolean(error instanceof NetworkFetchError || targetUrl || error?.kind);
  return inform({
    title: isNet ? m("Remote Resource Error") : m("Library"),
    paragraphs: formatNetworkFailureParagraphs(error, { label: logicalPath, url: targetUrl }),
  });
}

/** Format 3 mounted file row (used in L2 Libraries and dissolved/session Format 3 files in L1 Session). */
function mountFileRow(mount, logicalPath, index, total, { groupKey = null, onReorder } = {}) {
  const entry = mount.manifest.files[logicalPath];
  const isSessionMount = mount.mountId === SESSION_MOUNT_ID;
  const wsPath = workspacePathOf(mount, logicalPath);
  const rootSrc = currentSource()?.entrySource ?? currentSource();
  const active = rootSrc?.mountId === mount.mountId && rootSrc?.logicalPath === logicalPath;
  const isEntry = (mount.manifest.entries || []).includes(logicalPath);
  const hasOverride = mountStore.hasOverrides(mount.mountId, logicalPath);

  const row = document.createElement("li");
  row.className = "pool-row lib-mount-file";
  row.dataset.path = wsPath;
  row.dataset.mount = mount.mountId;
  row.dataset.logicalPath = logicalPath;
  row.classList.toggle("current", active);
  if (active) row.setAttribute("aria-current", "true");

  const label = !isSessionMount && entry?.label ? `${entry.label} (${logicalPath})` : logicalPath;
  const tooltip = isSessionMount && entry?.label
    ? `${entry.label}\n${logicalPath}\n${physicalDisplayOf(entry)}`
    : `${logicalPath}\n${physicalDisplayOf(entry)}`;
  const open = button(label, (e) => {
    const rules = summarizeRules(mount.manifest, mountStore.getMountOverrides(mount.mountId));
    inspected = {
      kind: "mount-file",
      mountId: mount.mountId,
      title: entry?.label || pathBasename(logicalPath),
      scope: isSessionMount ? m("Session") : mountDisplayName(mount, locale()),
      trust: entry?.trust || mount.manifest.trust || "local-user",
      logicalPath,
      physicalPath: physicalDisplayOf(entry),
      rulesSummary: mountFileRulesSummary(rules, hasOverride),
    };
    renderDetailsCard();
    void openMountEntry(mount.mountId, logicalPath, {
      navigateLocation: false,
      promptDisplay: !isSessionMount,
      options: { newWindow: e.shiftKey },
    }).catch((error) => reportMountOpenError(error, logicalPath, entry));
  }, tooltip);
  open.className = "pool-open";
  setAttr(open, "aria-label", m`Open ${logicalPath}`);
  append(row, open);

  if (!isSessionMount && isEntry) {
    const tag = span("lib-pill lib-pill-entry", m("entry"));
    setAttr(tag, "title", m("Manifest entry point"));
    append(row, tag);
  }
  if (hasOverride) {
    const tag = span("lib-pill lib-pill-override", m("override"));
    setAttr(tag, "title", m("Active session redirect override"));
    append(row, tag);
  }
  if (isRemoteTrust(entry?.trust)) {
    const tag = span("lib-pill lib-pill-remote", m("remote"));
    setAttr(tag, "title", m("Remote (HTTPS) origin — isolated from local disk and PATH"));
    append(row, tag);
  }
  append(row, formatChip(wsPath, pathBasename(logicalPath), {
    mountId: mount.mountId,
    trust: entry?.trust ?? mount.manifest?.trust ?? "local-user",
  }));
  if (isSessionMount) {
    append(row, button(m("Exclude"), () => { void excludeSessionMountFile(logicalPath); }, m`Exclude ${logicalPath}`));
  }

  if (total > 1 && onReorder) {
    wireDrag(row, {
      kind: "file",
      groupKey: groupKey || (isSessionMount ? "session-files" : `mount-files:${mount.mountId}`),
      index,
      mountId: mount.mountId,
      onDrop: onReorder,
    });
  }
  return row;
}

/** Unmount an L2 Format 3 library (confirms if active & dirty; clears its session overrides). */
async function removeMountedLibrary(mountId) {
  const mount = mountStore.getMount(mountId);
  if (!mount || mountId === SESSION_MOUNT_ID) return false;
  const rootSrc = currentSource()?.entrySource ?? currentSource();
  const isActiveMount = rootSrc?.mountId === mountId;
  if (isActiveMount) {
    const closed = await closeDocument({
      beforeClose: async () => {
        mountStore.unmountLibrary(mountId);
        return true;
      },
    });
    if (!closed) return false;
  } else {
    mountStore.unmountLibrary(mountId);
  }
  expandedRules.delete(mountId);
  if (inspected?.mountId === mountId) inspected = null;
  render();
  return true;
}

/** Build an L2 Format 3 mounted library group with badges, rules summary, drag/keyboard reorder, and `⋯` menu. */
function mountedLibraryGroup(mount, libIndex, totalLibs) {
  const key = `mount:${mount.mountId}`;
  if (!expanded.has(key)) expanded.set(key, true);
  const title = mountDisplayName(mount, locale());
  const rules = summarizeRules(mount.manifest, mountStore.getMountOverrides(mount.mountId));
  const orderedFiles = mountStore.getOrderedFiles(mount.mountId);
  const rootSrc = currentSource()?.entrySource ?? currentSource();
  const isCurrentMount = rootSrc?.mountId === mount.mountId;

  const el = document.createElement("section");
  el.className = "lib-group lib-mounted";
  el.dataset.group = key;
  el.dataset.mount = mount.mountId;
  if (isCurrentMount) el.setAttribute("aria-current", "true");

  const head = document.createElement("div");
  head.className = "lib-group-head lib-mounted-head";

  const body = document.createElement("div");
  body.className = "lib-mounted-body";

  const toggle = button("", () => {
    const shown = !expanded.get(key);
    expanded.set(key, shown);
    toggle.setAttribute("aria-expanded", String(shown));
    body.hidden = !shown;
  }, title);
  toggle.className = "lib-toggle";
  toggle.setAttribute("aria-expanded", String(!!expanded.get(key)));
  append(toggle, span("chevron", ""), span("lib-title", title));

  // Entry badge / switcher
  const entryLabel = mount.activeEntry || mount.manifest.entries?.[0];
  if (entryLabel) {
    const entryBadge = span("lib-pill lib-entry-badge", pathBasename(entryLabel));
    setAttr(entryBadge, "title", m`Entry: ${entryLabel}`);
    append(toggle, entryBadge);
  }

  // Rule indicator badges (`paths`, `redirects`, `config`, `remote`)
  const badges = document.createElement("span");
  badges.className = "lib-rule-badges";
  if (rules.pathCount > 0) append(badges, span("lib-pill lib-pill-rule", m`paths ${rules.pathCount}`));
  if (rules.redirectCount > 0) append(badges, span("lib-pill lib-pill-rule", m`redirects ${rules.redirectCount}`));
  if (rules.hasConfig) append(badges, span("lib-pill lib-pill-rule", m("config")));
  if (isRemoteTrust(mount.manifest.trust)) append(badges, span("lib-pill lib-pill-remote", m("remote")));
  if (badges.childElementCount) append(toggle, badges);
  append(toggle, span("lib-count", String(orderedFiles.length)));

  // `⋯` overflow action menu
  const more = button("⋯", (e) => {
    e.stopPropagation();
    const multiEntry = (mount.manifest.entries?.length || 0) > 1;
    const menuItems = [
      ...(multiEntry ? [{
        label: m("Switch Entry…"),
        action: "switch-entry",
        run: async () => {
          const picked = await chooseMountEntry(mount, true);
          if (!picked) return;
          try {
            await openMountEntry(mount.mountId, picked, { navigateLocation: true, promptDisplay: true });
          } catch (error) {
            await reportMountOpenError(error, picked, mount.manifest?.files?.[picked]);
          }
        },
      }] : []),
      {
        label: m("Dissolve into Session…"),
        action: "dissolve-library",
        run: () => void openDissolveDialog(mount.mountId, {
          existingSessionPaths: items.filter((i) => !i.builtin && !unitOf(i.source)).map((i) => i.path.replace(/^\//, "")),
          onCommitted: () => {
            expandedRules.delete(mount.mountId);
            render();
          },
        }),
      },
      {
        label: m("View / Edit Manifest JSON…"),
        action: "edit-manifest-json",
        run: () => void openManifestEditorDialog(mount.mountId, { onUpdated: () => render() }),
      },
      ...(totalLibs > 1 ? [
        "-",
        {
          label: m("Move Up"),
          action: "move-library-up",
          disabled: libIndex === 0,
          run: () => mountStore.moveLibrary(mount.mountId, -1),
        },
        {
          label: m("Move Down"),
          action: "move-library-down",
          disabled: libIndex === totalLibs - 1,
          run: () => mountStore.moveLibrary(mount.mountId, 1),
        },
      ] : []),
      "-",
      { label: m("Reset Order: By Name"), action: "order-name", run: () => mountStore.resetFileOrder(mount.mountId, "name") },
      { label: m("Reset Order: By Path"), action: "order-path", run: () => mountStore.resetFileOrder(mount.mountId, "path") },
      { label: m("Reset Order: Manifest Order"), action: "order-manifest", run: () => mountStore.resetFileOrder(mount.mountId, "manifest") },
      "-",
      {
        label: m("Remove Library"),
        action: "remove-library",
        danger: true,
        run: () => void removeMountedLibrary(mount.mountId),
      },
    ];
    openFloatingMenu(more, menuItems);
  }, m`Library actions for ${title}`);
  more.className = "lib-act lib-more-btn";
  setAttr(more, "aria-haspopup", "menu");

  append(head, toggle, more);

  // Clicking/focusing header updates details card with library-level info.
  head.addEventListener("click", () => {
    inspected = {
      kind: "mount-library",
      mountId: mount.mountId,
      title: mountDisplayName(mount, locale()),
      scope: m`Library (${mount.mountId})`,
      trust: mount.manifest.trust || "local-user",
      logicalPath: mount.activeEntry || m("(library root)"),
      physicalPath: mount.base || mount.name || m("(in memory)"),
      rulesSummary: joinDot([
        countPaths(rules.pathCount),
        countRedirects(rules.redirectCount),
        ...(rules.configFlags.length ? [rules.configFlags.join(", ")] : []),
      ]),
    };
    renderDetailsCard();
  });

  // Pointer drag-and-drop reorder between L2 library headers (visual only, preserves isolation).
  if (totalLibs > 1) {
    wireDrag(head, {
      kind: "library",
      groupKey: "libraries",
      index: libIndex,
      mountId: mount.mountId,
      onDrop: (from, to) => mountStore.reorderLibraries(from, to),
    });
  }

  // Collapsible read-only `paths` / `redirects` summary panel at top of library group.
  if (rules.pathCount > 0 || rules.redirectCount > 0 || rules.hasConfig) {
    const details = document.createElement("details");
    details.className = "lib-rules-summary";
    details.open = expandedRules.has(mount.mountId);
    details.addEventListener("toggle", () => {
      if (details.open) expandedRules.add(mount.mountId);
      else expandedRules.delete(mount.mountId);
    });
    const summary = document.createElement("summary");
    const summaryParts = [];
    if (rules.pathCount) summaryParts.push(countPaths(rules.pathCount));
    if (rules.redirectCount) summaryParts.push(countRedirects(rules.redirectCount));
    if (rules.hasConfig) summaryParts.push(m`config (${rules.configFlags.join(", ")})`);
    setText(summary, m`Rules: ${joinDot(summaryParts)}`);
    details.append(summary);

    const ruleList = document.createElement("ul");
    ruleList.className = "lib-rules-list";
    for (const p of rules.paths) {
      const li = document.createElement("li");
      setText(
        li,
        p.subfolders
          ? m`PATH [${p.scope}]: ${p.path || "."} (subfolders) · for ${p.forUsages.join(",")}`
          : m`PATH [${p.scope}]: ${p.path || "."} · for ${p.forUsages.join(",")}`,
      );
      ruleList.append(li);
    }
    for (const r of rules.redirects) {
      const li = document.createElement("li");
      const targetRef = `${r.target}${r.definition ? `#${r.definition}` : ""}`;
      const baseRule = `${r.kind} [${r.scope}]: ${r.match} → ${targetRef}`;
      const extra = r.candidatesCount ? r.candidatesCount - 1 : 0;
      const isOverride = r.sourceKind === "override";
      let lineText = baseRule;
      if (extra === 1 && isOverride) {
        lineText = m`${baseRule} (+1 version) [session override]`;
      } else if (extra > 1 && isOverride) {
        lineText = m`${baseRule} (+${extra} versions) [session override]`;
      } else if (extra === 1) {
        lineText = m`${baseRule} (+1 version)`;
      } else if (extra > 1) {
        lineText = m`${baseRule} (+${extra} versions)`;
      } else if (isOverride) {
        lineText = m`${baseRule} [session override]`;
      }
      setText(li, lineText);
      if (isOverride) li.classList.add("is-override");
      ruleList.append(li);
    }
    details.append(ruleList);
    body.append(details);
  }

  const list = document.createElement("ul");
  list.className = "pool-list lib-mount-files";
  orderedFiles.forEach((lp, idx) => {
    const row = mountFileRow(mount, lp, idx, orderedFiles.length, {
      onReorder: (from, to) => mountStore.reorderFiles(mount.mountId, from, to),
    });
    append(list, row);
    if (row.classList.contains("current")) showIncludesAfter(row, mount);
  });
  if (!orderedFiles.length) {
    const empty = document.createElement("li");
    empty.className = "lib-empty";
    setText(empty, m("No files."));
    append(list, empty);
  }
  body.hidden = !expanded.get(key);
  append(body, list);
  append(el, head, body);
  return el;
}

function fileRow(item, kind, { drag = null } = {}) {
  const row = document.createElement(kind === "temporary" ? "div" : "li");
  row.className = "pool-row";
  row.dataset.path = item.path || "";
  if (kind === "temporary") row.classList.add("pool-temporary");
  const rootSrc = currentSource()?.entrySource ?? currentSource();
  const active = kind === "temporary"
    ? currentSource() === item.source
    : !rootSrc?.mountId && currentPath === item.path && !unitOf(currentSource());
  row.classList.toggle("current", active);
  if (active) row.setAttribute("aria-current", "true");
  const open = button(item.name, (e) => {
    inspected = {
      title: item.name,
      scope: kind === "path" ? m("Global PATH") : kind === "builtin" ? m("Built-in") : kind === "public" ? m("Bundled Package") : kind === "external" ? m("External Manifest") : m("Session"),
      trust: item.source?.trust || (kind === "builtin" ? "builtin" : isRemoteSource(item.source) ? "remote" : "local-user"),
      logicalPath: (item.path || item.name || "").replace(/^\//, ""),
      physicalPath: item.source?.url || item.path || item.name,
      rulesSummary: kind === "path" ? m("Global PATH directory search") : kind === "builtin" ? m("Read-only built-in package") : m("Session resolution"),
    };
    renderDetailsCard();
    navigate({ source: item.source }, { newWindow: e.shiftKey });
  }, item.path || item.name);
  open.className = "pool-open";
  setAttr(open, "aria-label", m`Open ${item.name}`);
  append(row, open);
  if (kind === "path") append(row, formatChip(item.path, item.name));
  if (kind === "builtin" || kind === "temporary" || kind === "external" || kind === "public") {
    append(row, span("pool-badge", kind === "temporary" ? m("temporary · not searched") : m("read only")));
  } else if (kind === "files") fileActions(row, item);
  if (drag) {
    wireDrag(row, drag);
  }
  return row;
}

function group(key, title, files, kind, pathInfo) {
  const el = document.createElement("section");
  el.className = "lib-group";
  if (kind === "path") el.classList.add("lib-path-group");
  el.dataset.group = key;
  const head = document.createElement("div");
  head.className = "lib-group-head";
  const list = document.createElement("ul");
  list.className = "pool-list";
  if (kind === "files") list.id = "pool-list";
  const toggle = button("", () => {
    const shown = !expanded.get(key);
    expanded.set(key, shown);
    toggle.setAttribute("aria-expanded", String(shown));
    list.hidden = !shown;
  }, title);
  toggle.className = "lib-toggle";
  toggle.setAttribute("aria-expanded", String(!!expanded.get(key)));
  append(toggle, span("chevron", ""));
  if (pathInfo) {
    const path = span("lib-path", title);
    setAttr(path, "title", title);
    append(toggle, span("lib-ordinal", `PATH ${pathInfo.index + 1}`), path);
    if (pathInfo.deep) append(toggle, span("lib-deep", m("with sub-folders")));
  } else append(toggle, span("lib-title", title));
  append(toggle, span("lib-count", String(files.length)));
  append(head, toggle);

  // Reset Order menu for Session Files when 2+ files are present.
  if (kind === "files" && files.length > 1) {
    const keys = files.map((f) => f._orderKey ?? f.path);
    const resetBtn = button("⇅", (e) => {
      e.stopPropagation();
      openFloatingMenu(resetBtn, [
        { label: m("Reset Order: By Name"), action: "order-name", run: () => resetSessionOrder("name", keys) },
        { label: m("Reset Order: By Path"), action: "order-path", run: () => resetSessionOrder("path", keys) },
        { label: m("Reset Order: Manifest Order"), action: "order-manifest", run: () => resetSessionOrder("manifest", keys) },
      ]);
    }, m("Reset file order"));
    resetBtn.className = "lib-act lib-order-btn";
    setAttr(resetBtn, "aria-haspopup", "menu");
    append(head, resetBtn);
  }

  if (pathInfo) {
    const { index, all } = pathInfo;
    if (all.length > 1) {
      wireDrag(head, {
        kind: "path",
        groupKey: "global-paths",
        index,
        onDrop: (from, to) => void reorderPathDirs(from, to),
      });
    }
    for (const [label, tooltip, delta] of [["↑", m("Move up in PATH"), -1], ["↓", m("Move down in PATH"), 1], ["×", m("Remove from PATH"), 0]]) {
      const act = button(label, () => update(async () => {
        const next = paths();
        if (delta) [next[index], next[index + delta]] = [next[index + delta], next[index]];
        else next.splice(index, 1);
        await save("search-paths", next);
        if (!delta) await saveDeepPaths(next);
      }, true), tooltip);
      act.className = "lib-act";
      act.disabled = delta !== 0 && (index + delta < 0 || index + delta >= all.length);
      append(head, act);
    }
  }
  list.hidden = !expanded.get(key);
  if (pathInfo && scanned.get(title)?.truncated) {
    const note = document.createElement("li");
    note.className = "lib-warning";
    setText(note, m`Only the first ${500} sub-folders are searched; add deeper folders as PATH entries of their own.`);
    append(list, note);
  }
  const sessionKeys = kind === "files" ? files.map((f) => f._orderKey ?? f.path) : null;
  files.forEach((entry, idx) => {
    const item = entry._rawItem ?? entry;
    let row;
    if (kind === "manifests") {
      row = manifestRow(item);
    } else if (kind === "files" && entry._sessionMountLp) {
      row = mountFileRow(mountStore.getSession(), entry._sessionMountLp, idx, files.length, {
        groupKey: "session-files",
        onReorder: (from, to) => reorderSessionFiles(sessionKeys, from, to),
      });
    } else {
      const drag = kind === "files" && files.length > 1
        ? {
            kind: "file",
            groupKey: "session-files",
            index: idx,
            onDrop: (from, to) => reorderSessionFiles(sessionKeys, from, to),
          }
        : null;
      row = fileRow(item, kind, { drag });
    }
    append(list, row);
    if (kind === "files" && row.classList.contains("current")) {
      showIncludesAfter(row, entry._sessionMountLp ? mountStore.getSession() : null);
    }
  });
  if (!files.length) {
    const empty = document.createElement("li");
    const error = pathInfo && scanned.get(title)?.error;
    empty.className = error ? "lib-warning" : "lib-empty";
    setText(empty, error || (kind === "path" ? m("No packages or netlists found.") : m("No files.")));
    append(list, empty);
  }
  append(el, head, list);
  return el;
}

/** Build one of the 4 sidebar layers (`session`, `libraries`, `environment`, `builtin`). */
function layerSection(layerKey, heading, children, { actions = [] } = {}) {
  const sec = document.createElement("section");
  sec.className = "lib-layer";
  sec.dataset.layer = layerKey;
  const head = document.createElement("div");
  head.className = "lib-layer-head";
  append(head, span("lib-layer-title", heading), ...actions);
  append(sec, head, ...children);
  return sec;
}

function render() {
  const groups = $("library-groups");
  if (!groups) return;
  groups.replaceChildren();

  // Collect loose Session files + Format 2 manifests.
  const looseFiles = [];
  const current = unitOf(currentSource());
  const manifests = new Map();
  if (current) manifests.set(libraryKey(current.library), { library: current.library, current, opened: [] });
  for (const item of items) {
    if (item.builtin) continue;
    const unit = unitOf(item.source);
    if (!unit) { looseFiles.push({ _orderKey: item.path, _rawItem: item }); continue; }
    const key = libraryKey(unit.library);
    if (!manifests.has(key)) manifests.set(key, { library: unit.library, opened: [] });
    const g = manifests.get(key);
    if (g.library === unit.library) g.opened.push(item);
  }

  // Merge Format 3 `kind: "session"` / dissolved files into Layer 1 Session Files.
  const sessionMountFiles = mountStore.getOrderedFiles(SESSION_MOUNT_ID).map((lp) => ({
    _orderKey: `session:${lp}`,
    _sessionMountLp: lp,
    path: workspacePathOf(mountStore.getSession(), lp),
    name: lp,
  }));
  const combinedSessionMap = new Map();
  for (const f of looseFiles) combinedSessionMap.set(f._orderKey, f);
  for (const f of sessionMountFiles) combinedSessionMap.set(f._orderKey, f);
  const orderedSessionFiles = [];
  const seenSession = new Set();
  for (const k of sessionVisualOrder) {
    if (combinedSessionMap.has(k) && !seenSession.has(k)) {
      seenSession.add(k);
      orderedSessionFiles.push(combinedSessionMap.get(k));
    }
  }
  for (const [k, f] of combinedSessionMap.entries()) {
    if (!seenSession.has(k)) {
      seenSession.add(k);
      orderedSessionFiles.push(f);
    }
  }

  // Layer 1: Session (temporary clipboard slot + loose files + `kind: "session"` / dissolved files).
  const layer1Children = [];
  if (temporary) layer1Children.push(fileRow(temporary, "temporary"));
  layer1Children.push(group("files", m("Files"), orderedSessionFiles, "files"));
  append(groups, layerSection("session", m("Session"), layer1Children));

  // Layer 2: Libraries (0..N isolated Format 3 mounts + Format 2 libraries + Format 1 external manifests).
  const mountedLibraries = mountStore.getLibraries();
  const layer2Children = [];
  mountedLibraries.forEach((mount, idx) => {
    layer2Children.push(mountedLibraryGroup(mount, idx, mountedLibraries.length));
  });
  if (manifests.size) {
    layer2Children.push(group("manifests", m("Library manifests"), [...manifests.values()], "manifests"));
  }
  if (external && shell.externalFile) {
    const root = `/${external.id}/`;
    const extFiles = Object.keys(external.files).sort().map((path) => ({ path, name: path.slice(root.length), source: shell.externalFile(external, path) }));
    layer2Children.push(group("external", m`From external manifest · ${external.id} · read only`, extFiles, "external"));
  }
  if (layer2Children.length) {
    const lang = uiLanguages().find((l) => l.code === locale())?.lang || "en";
    const layer2Actions = [];
    if (mountedLibraries.length > 1) {
      const resetLibBtn = button("⇅", (e) => {
        e.stopPropagation();
        openFloatingMenu(resetLibBtn, [
          { label: m("Reset Order: By Name"), action: "lib-order-name", run: () => mountStore.resetLibraryOrder("name", lang) },
          { label: m("Reset Order: Mount Order"), action: "lib-order-mount", run: () => mountStore.resetLibraryOrder("mount", lang) },
        ]);
      }, m("Reset library order"));
      resetLibBtn.className = "lib-act lib-order-btn";
      setAttr(resetLibBtn, "aria-haspopup", "menu");
      layer2Actions.push(resetLibBtn);
    }
    append(groups, layerSection("libraries", m("Libraries"), layer2Children, { actions: layer2Actions }));
  }

  // Layer 3: Global PATH & Bundled Packages.
  const layer3Children = [];
  const deep = deepPaths();
  const configuredPaths = shell.pathPackages ? paths() : [];
  if (shell.pathPackages) configuredPaths.forEach((dir, index, all) => {
    const prefix = dir.replace(/\\/g, "/").replace(/\/$/, "") + "/";
    const pathFiles = (scanned.get(dir)?.files || []).map((path) => ({
      path, name: path.startsWith(prefix) ? path.slice(prefix.length) : path, source: pathItem(path).source,
    }));
    layer3Children.push(group(`path:${dir}`, dir, pathFiles, "path", { index, all, deep: deep.has(dir) }));
  });
  if (bundledPackages.length) {
    const pubFiles = bundledPackages.map((p) => ({ path: p.path, name: `${p.name} ${p.version}`,
      source: { ...(shell.pathItem?.(p.path)?.source ?? { path: p.path, name: p.path }), library: true, readonly: true } }));
    layer3Children.push(group("public", m("Public packages (bundled)"), pubFiles, "public"));
  }
  if (layer3Children.length) {
    const layer3Actions = [];
    if (configuredPaths.length > 1) {
      const resetPathBtn = button("⇅", (e) => {
        e.stopPropagation();
        openFloatingMenu(resetPathBtn, [
          { label: m("Reset Order: By Name"), action: "path-order-name", run: () => void resetPathOrder("name") },
          { label: m("Reset Order: By Path"), action: "path-order-path", run: () => void resetPathOrder("path") },
        ]);
      }, m("Reset PATH order"));
      resetPathBtn.className = "lib-act lib-order-btn";
      setAttr(resetPathBtn, "aria-haspopup", "menu");
      layer3Actions.push(resetPathBtn);
    }
    append(groups, layerSection("environment", m("Global PATH & Bundled Packages"), layer3Children, { actions: layer3Actions }));
  }

  // Layer 4: Built-in (collapsed by default).
  append(groups, layerSection("builtin", m("Built-in"), [
    group("builtin", m("Built-in"), items.filter((i) => i.builtin), "builtin"),
  ]));

  setText($("library-status"), libraryErrors.join("\n"));
  renderDetailsCard();
}

export async function startPool() {
  showAutoInclude();
  // The core's formats, which a build is given only the choices of. The desktop lists them at once;
  // the web's core may take long to start, so the web does not wait: until a list comes (or the
  // first Document brings one), its choices go as they are, and the core checks them itself.
  const listing = shell.formats?.().then(setFormatList, () => {});
  if (shell.pathPackages) await listing;
  showIncludeStd();
  $("include-std").addEventListener("change", (e) => toggleIncludeStd(e.target.checked));
  $("auto-include").addEventListener("change", (e) => toggleAutoInclude(e.target.checked));
  // the public packages a desktop bundles (the local program's too), in a group of their own; none in the build without them
  if (shell.bundledPackages) bundledPackages = await shell.bundledPackages().then((info) => info.packages || [], () => []);
  if (shell.bundledFiles) {
    const bundled = await shell.bundledFiles();
    items = Object.entries(bundled).map(([path, text]) => ({ path, name: path.replace("<bundled>/", ""), builtin: true,
      source: { path, name: path, text: shell.coreInPage ? text : undefined, readonly: true } }));
  }
  $("include-file").addEventListener("click", () => includeFiles("file"));
  $("include-folder").addEventListener("click", () => includeFiles("folder"));
  $("include-library").hidden = !shell.includeLibrary;
  $("include-library").addEventListener("click", () => includeFiles("library"));
  $("add-path").hidden = !shell.pathPackages;
  // the desktop's settings file; a shell with no settings file says nothing of it, rather than "null"
  setText($("path-note"), shell.pathPackages ? (settingsPath ? m`Settings: ${settingsPath}` : "")
    : m("Browsers cannot search local directories. Include files or folders above; Library files remain until this tab closes."));
  $("add-path-subfolders").hidden = !shell.pathPackages;
  $("add-path").addEventListener("click", () => addPath(false));
  $("add-path-subfolders").addEventListener("click", () => addPath(true));
  shell.onInclude?.((added) => update(() => {
    if (!added.length) return false;
    addItems(added);
    showPane("files", { focus: false });
  }));
  window.addEventListener("library-shown", () => { if (!changing && !isLoading()) scanPaths().catch(console.error); });
  window.addEventListener("language-changed", () => { if ($("library-groups").querySelector(".lib-manifest, .lib-mounted") || !$("library-details")?.hidden) render(); });
  window.addEventListener("settings-error", (event) => {
    setText($("path-note"), m`Settings could not be saved: ${event.detail}`);
  });
  window.addEventListener("public-package-status", event => {
    const note = document.getElementById("public-package-status");
    setText(note, event.detail);
    note.hidden = !event.detail;
  });
  if (shell.publicPackages) {
    const note = span("lib-note", "");
    note.id = "public-package-status";
    note.hidden = true;
    $("library-groups").before(note);
    shell.publicPackages().catch(() => {});
  }
  setSessionContextProviders({ getGlobalPaths: pathGroups, getLooseSessionItems: poolSnapshot });
  if (!mountSubscribed) {
    mountSubscribed = true;
    mountStore.subscribe(() => render());
  }
  render();
  // The desktop's PATH must be scanned before the first build. The web has no PATH, and its index
  // waits for the core, as every build waits for the index itself (shell.setPool): startup need not.
  const scanning = scanPaths();
  if (shell.pathPackages) await scanning;
  else scanning.catch((e) => console.error(e));
}

export const poolSnapshot = () => items.filter((i) => !i.builtin);
/** The desktop's PATH directories in their order: each with whether its sub-folders are searched, and its files. */
export const pathGroups = () => shell.pathPackages
  ? paths().map((dir) => ({ dir, subfolders: deepPaths().has(dir), files: (scanned.get(dir)?.files || []).slice() }))
  : [];

/**
 * Put a project's files in the Library in place of its Files (project.js), with the formats chosen
 * for some of them and its settings, before its entry is opened: nothing is built here. False when
 * the Library is busy.
 */
export async function setProjectFiles(added, formats = {}, settings = {}, source = null) {
  if (changing) return false;
  changing = true;
  try {
    items = items.filter((i) => i.builtin);
    temporary = null;
    external = null;
    addItems(added);
    // the project's own formats win over choices kept for these files, for this page: the settings keep the user's
    for (const [path, name] of Object.entries(formats)) await chooseFormat(filePath(path), name, { session: true, source });
    if (typeof settings.autoInclude === "boolean" && settings.autoInclude !== (load("auto-include", true) === true)) {
      await save("auto-include", settings.autoInclude);
      showAutoInclude();
    }
    await syncPool();
    render();
    return true;
  } finally {
    changing = false;
  }
}
/** Export includes every built-in, even unused packages, and the clipboard's separate slot. */
export const librarySnapshot = () => ({ items: indexedItems(), temporary: temporary?.source || null });
/** Full Library snapshot preserving distinct workspaces, units and comment owners for project export. */
export const projectSnapshot = () => ({
  chosenFormat: snapshotFormats(currentSource(), items),
  items: items.map((item) => {
    const owner = shell.commentOwner?.(item.source);
    return owner ? { ...item, owner } : item;
  }),
  temporary: temporary?.source || null,
});
export async function restorePool(pool) {
  addItems(pool);
  await syncPool();
  render();
}
