import { m, tr } from "./i18n.js";
// Projects: the files of the Library in one ZIP archive with their manifest, rnl-project.json
// (manifest.js), which says the entry, the pool in its order, the formats chosen, the level shown,
// the desktop's PATH and the Library's settings. Download Project (web) and Save Project (desktop)
// write one; Open Project reads one back: its files go in the Library, and its entry opens as it was.
import { form, inform, modal } from "./dialog.js";
import { isCommentFile, sourcesOf } from "./comment-names.js";
import { changes, fileText, unappliedPaths } from "./edits.js";
import { confirmLeave, note } from "./editor.js";
import { getOrFetchCachedContent } from "./file-reading.js";
import { showLevel, showManifestLevel } from "./manifest-bar.js";
import { currentDisplay, displayBox, offerDisplay } from "./display.js";
import { prepareProjectFiles, resolveCommentTargets } from "./library-files.js";
import {
  SESSION_MOUNT_ID,
  createMountStore,
  logicalPathFromWorkspace,
  mountStore,
  normalizeLogicalPath,
  physicalKeyOf,
  serializeManifestForJson,
  workspacePathOf,
} from "./library-mounts.js";
import { checkManifest, loadManifest, PROJECT_MANIFEST, writeManifest } from "./manifest.js";
import {
  buildIntegrityConstraint,
  mergeManifestsViaRust,
  openMountEntry,
  parseManifestViaRust,
  verifyIntegrity,
} from "./manifest-engine.js";
import { isNetworkAllowed, networkFetch } from "./network.js";
import { currentSource, isLoading, openSource } from "./open.js";
import { setPane, setSidebar } from "./panels.js";
import { isLibraryChanging, pathGroups, projectSnapshot, setProjectFiles } from "./pool.js";
import {
  bindingSnapshot,
  collectUnitReadings,
  expandBindings,
  projectReading,
  projectSelection,
  reviewProject,
  verifyFormat3Reading,
  verifyReading,
} from "./project-review.js";
import { shell } from "./shell.js";
import { sourcePath } from "./source-path.js";
import { current, doc } from "./state.js";
import { fileFormats } from "./formats.js";
import { includeStd } from "./standard-package.js";
import { textHash } from "./file-results.js";
import { unitOf, unitSource } from "./units.js";
import { load } from "./util.js";
import { entrySource } from "./visit-source.js";
import { archiveNames, libraryZip, projectPaths, readZip } from "./zip.js";

const encoder = new TextEncoder();
let busy = false;
let nextProjectArchiveId = 1000;

const canonical = (path) => path.replace(/^\/?<pool>(?=\/)/, "");
const baseName = (path) => path.replace(/\/+$/, "").split("/").pop();
const stem = (path) => baseName(path).replace(/\.[^.]*$/, "") || "project";

async function sha256Hex(bytes) {
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

/** Checkbox for choosing whether to bake active session overrides into an exported Format 3 archive. */
function overrideBox() {
  const row = document.createElement("label");
  row.className = "dialog-choice";
  const box = document.createElement("input");
  box.type = "checkbox";
  box.id = "include-overrides";
  box.checked = true;
  const text = document.createElement("span");
  text.textContent = m("Include session overrides (redirects and version choices)");
  row.append(box, text);
  return { row, box, key: "includeOverrides" };
}

/** Identify the active Format 3 export scope (current mounted library or Session with F3 mounts/overrides), or null for Format 1. */
function activeFormat3Scope(saved) {
  const entrySrc = entrySource(saved.source);
  if (entrySrc?.mountId) {
    const mount = mountStore.getMount(entrySrc.mountId);
    if (!mount) return null;
    return {
      mount,
      kind: mount.mountId === SESSION_MOUNT_ID ? "session" : "library",
      isMounted: true,
      activeLogicalPath: normalizeLogicalPath(entrySrc.logicalPath || ""),
    };
  }
  // Format 1 external manifests and legacy Format 2 library units always stay on the
  // original Format 1 export path, never mixing in background Format 3 Session state.
  if (entrySrc?.external || unitOf(saved.source)) return null;
  const session = mountStore.getSession();
  const hasSessionFiles = Object.keys(session.manifest?.files || {}).length > 0;
  const hasSessionOverrides = mountStore.hasOverrides(SESSION_MOUNT_ID);
  if (hasSessionFiles || hasSessionOverrides) {
    return {
      mount: session,
      kind: "session",
      isMounted: false,
      activeLogicalPath: null,
    };
  }
  return null;
}

/** Extract explicit `path="..."` / `path='...'` targets from `@USE-PACKAGE(...)` directives in a file's text. */
function extractUsePackagePaths(text) {
  const out = [];
  if (typeof text !== "string" || !text.includes("USE-PACKAGE")) return out;
  const re = /@USE-PACKAGE\s*\(([^)]*)\)/gi;
  let match;
  while ((match = re.exec(text)) !== null) {
    const body = match[1];
    const pathMatch = /\bpath\s*=\s*(?:"([^"]+)"|'([^']+)')/i.exec(body);
    if (pathMatch) {
      const target = (pathMatch[1] ?? pathMatch[2] ?? "").trim();
      if (target) out.push(target);
    }
  }
  return out;
}

/** Collect every logical target referenced by a Format 3 redirect table (include, package, subckt + candidates + symbols). */
function collectRedirectTargetPaths(redirects, mapTarget = (t) => normalizeLogicalPath(t)) {
  const out = [];
  if (!redirects || typeof redirects !== "object") return out;
  const pushTarget = (raw) => {
    if (typeof raw !== "string" || !raw) return;
    const mapped = mapTarget(raw);
    if (mapped && !out.includes(mapped)) out.push(mapped);
  };
  for (const rule of Object.values(redirects.include || {})) {
    if (typeof rule === "string") pushTarget(rule);
    else if (rule?.to) pushTarget(rule.to);
    else if (rule?.sections) {
      for (const target of Object.values(rule.sections)) {
        if (typeof target === "string") pushTarget(target);
        else if (target?.to) pushTarget(target.to);
      }
    }
  }
  for (const rule of Object.values(redirects.package || {})) {
    if (typeof rule === "string") pushTarget(rule);
    else if (rule?.to) pushTarget(rule.to);
    else if (rule?.versions) {
      for (const target of Object.values(rule.versions)) {
        if (typeof target === "string") pushTarget(target);
        else if (target?.to) pushTarget(target.to);
      }
    }
  }
  for (const rule of Object.values(redirects.subckt || {})) {
    const list = Array.isArray(rule)
      ? rule
      : Array.isArray(rule?.candidates)
        ? rule.candidates
        : Array.isArray(rule?.targets)
          ? rule.targets
          : rule ? [rule] : [];
    for (const item of list) {
      if (typeof item === "string") pushTarget(item);
      else if (item && typeof item === "object") {
        if (item.to) pushTarget(item.to);
        if (item.symbol) pushTarget(item.symbol);
      }
    }
  }
  return out;
}

/** Deep-clone and remap a serialized Format 3 redirect table onto archive logical paths, checking selected membership. */
function remapJsonRedirects(redirects, mapTarget, selectedSet, ownerLabel) {
  if (!redirects || typeof redirects !== "object") return undefined;
  const out = {};
  const resolveTarget = (raw) => {
    const mapped = mapTarget(raw);
    if (!mapped || !selectedSet.has(mapped)) {
      throw new Error(`Cannot export: ${ownerLabel} references "${raw}", which is not selected.`);
    }
    return mapped;
  };
  if (redirects.include && Object.keys(redirects.include).length) {
    out.include = {};
    for (const [k, rule] of Object.entries(redirects.include)) {
      if (typeof rule === "string") {
        out.include[k] = resolveTarget(rule);
      } else if (rule?.sections) {
        const sections = {};
        for (const [sec, target] of Object.entries(rule.sections)) {
          sections[sec] = typeof target === "string"
            ? resolveTarget(target)
            : { ...target, to: resolveTarget(target.to) };
        }
        out.include[k] = { sections };
      } else if (rule?.to) {
        out.include[k] = { ...rule, to: resolveTarget(rule.to) };
      }
    }
  }
  if (redirects.package && Object.keys(redirects.package).length) {
    out.package = {};
    for (const [k, rule] of Object.entries(redirects.package)) {
      if (typeof rule === "string") {
        out.package[k] = resolveTarget(rule);
      } else if (rule?.versions) {
        const versions = {};
        for (const [ver, target] of Object.entries(rule.versions)) {
          versions[ver] = typeof target === "string" ? resolveTarget(target) : resolveTarget(target.to);
        }
        out.package[k] = { versions };
      } else if (rule?.to) {
        out.package[k] = resolveTarget(rule.to);
      }
    }
  }
  if (redirects.subckt && Object.keys(redirects.subckt).length) {
    out.subckt = {};
    for (const [k, rule] of Object.entries(redirects.subckt)) {
      const mapEntry = (item) => {
        if (typeof item === "string") return resolveTarget(item);
        const mapped = { ...item, to: resolveTarget(item.to) };
        if (mapped.symbol) mapped.symbol = resolveTarget(mapped.symbol);
        return mapped;
      };
      out.subckt[k] = Array.isArray(rule) ? rule.map(mapEntry) : mapEntry(rule);
    }
  }
  return Object.keys(out).length ? out : undefined;
}

/** Merge active runtime session overrides into a serialized file entry's `redirects` object. */
function mergeOverridesIntoJsonRedirects(baseRedirects, overrideTable, mapTarget, selectedSet, ownerLabel) {
  if (!overrideTable) return baseRedirects;
  const merged = {
    ...(baseRedirects?.include ? { include: { ...baseRedirects.include } } : {}),
    ...(baseRedirects?.package ? { package: { ...baseRedirects.package } } : {}),
    ...(baseRedirects?.subckt ? { subckt: { ...baseRedirects.subckt } } : {}),
  };
  const resolveTarget = (raw) => {
    const mapped = mapTarget(raw);
    if (!mapped || !selectedSet.has(mapped)) {
      throw new Error(`Cannot export: session override on ${ownerLabel} references "${raw}", which is not selected.`);
    }
    return mapped;
  };
  if (overrideTable.include && Object.keys(overrideTable.include).length) {
    merged.include ??= {};
    for (const [k, rule] of Object.entries(overrideTable.include)) {
      if (rule.kind === "direct") {
        const to = resolveTarget(rule.to);
        merged.include[k] = rule.section ? { to, section: rule.section } : to;
      } else if (rule.kind === "sections" && rule.sections) {
        const sections = {};
        for (const [sec, target] of Object.entries(rule.sections)) {
          const to = resolveTarget(target.to);
          sections[sec] = target.section ? { to, section: target.section } : to;
        }
        merged.include[k] = { sections };
      }
    }
  }
  if (overrideTable.package && Object.keys(overrideTable.package).length) {
    merged.package ??= {};
    for (const [k, rule] of Object.entries(overrideTable.package)) {
      if (rule.kind === "direct") {
        merged.package[k] = resolveTarget(rule.to);
      } else if (rule.kind === "versions" && rule.versions) {
        const versions = {};
        for (const [ver, to] of Object.entries(rule.versions)) {
          versions[ver] = resolveTarget(to);
        }
        merged.package[k] = { versions };
      }
    }
  }
  if (overrideTable.subckt && Object.keys(overrideTable.subckt).length) {
    merged.subckt ??= {};
    for (const [k, rule] of Object.entries(overrideTable.subckt)) {
      const targets = Array.isArray(rule?.candidates)
        ? rule.candidates
        : Array.isArray(rule?.targets)
          ? rule.targets
          : (rule ? [rule] : []);
      const mapped = targets.map((t) => {
        const entry = { to: resolveTarget(t.to) };
        if (t.definition) entry.definition = t.definition;
        if (t.symbol) entry.symbol = resolveTarget(t.symbol);
        if (t.label) entry.label = t.label;
        return entry;
      });
      if (mapped.length === 1) {
        const single = mapped[0];
        merged.subckt[k] = (!single.definition && !single.symbol && !single.label) ? single.to : single;
      } else if (mapped.length > 1) {
        merged.subckt[k] = mapped;
      }
    }
  }
  return Object.keys(merged).length ? merged : undefined;
}

/** Check whether a relative path is valid inside an offline Format 3 archive (no leading /, .., drive, or scheme). */
function isArchiveSafeRelPath(raw) {
  if (typeof raw !== "string") return false;
  const clean = raw.replaceAll("\\", "/").replace(/^\.\//, "");
  if (!clean) return true;
  if (clean.startsWith("/") || /^[a-z][a-z0-9+.-]*:/i.test(clean) || /^[A-Za-z]:/.test(clean)) return false;
  const parts = clean.split("/").filter(Boolean);
  return parts.every((p) => p !== "." && p !== "..");
}

/** Read raw bytes from a `sourceFor(diskPath)` handle, preserving BOM/Latin-1 bytes when available. */
async function readRawFromHandle(handle, diskPath) {
  if (!handle) return null;
  if (typeof handle.poolBytes === "function") {
    const raw = await handle.poolBytes(diskPath);
    if (raw) return raw instanceof Uint8Array ? raw : new Uint8Array(raw);
  }
  if (handle.files?.get?.(diskPath)) {
    const blob = await handle.files.get(diskPath)();
    if (blob) return new Uint8Array(await blob.arrayBuffer());
  }
  if (typeof handle.read === "function") {
    const text = await handle.read(diskPath, false);
    if (typeof text === "string") return encoder.encode(text);
  }
  if (typeof handle.open === "function") {
    const opened = await handle.open(false);
    if (opened?.text !== undefined) return encoder.encode(opened.text);
  }
  return null;
}

/** Create a single raw-byte reader for one file inside a Format 3 mount with strict offline remote guard. */
function mountEntryByteReader(mount, lp, entry, editedText, docText) {
  const wsPath = workspacePathOf(mount, lp);
  return async () => {
    if (typeof editedText === "string") {
      if (shell.encodeLike && entry?.anchored_source?.kind === "local" && entry.anchored_source.path) {
        try { return await shell.encodeLike(entry.anchored_source.path, editedText); } catch { /* fall back to UTF-8 */ }
      }
      return encoder.encode(editedText);
    }
    if (entry?.source?.kind === "text" && typeof entry.source.text === "string") {
      const bytes = encoder.encode(entry.source.text);
      await verifyIntegrity(bytes, entry.sha256, entry.size, lp);
      return bytes;
    }
    if (mount.readers?.has(lp)) {
      const bytes = await bytesOf(await mount.readers.get(lp)());
      await verifyIntegrity(bytes, entry?.sha256, entry?.size, lp);
      return bytes;
    }
    if (entry?.anchored_source?.kind === "local" && entry.anchored_source.path) {
      const diskPath = entry.anchored_source.path;
      const sourceFor = mount.fileSourceFor?.get(lp) ?? mount.sourceFor;
      let bytes = sourceFor ? await readRawFromHandle(sourceFor(diskPath), diskPath).catch(() => null) : null;
      if (!bytes && typeof shell.readFile === "function") {
        try { bytes = new Uint8Array(await shell.readFile(diskPath)); } catch { bytes = null; }
      }
      if (!bytes && typeof docText === "string") bytes = encoder.encode(docText);
      if (!bytes) throw new Error(`Could not read local file "${lp}" (${diskPath}).`);
      await verifyIntegrity(bytes, entry.sha256, entry.size, lp);
      return bytes;
    }
    if (entry?.anchored_source?.kind === "remote" && entry.anchored_source.url) {
      const url = entry.anchored_source.url;
      const physKey = physicalKeyOf(entry, `${mount.mountId}:${lp}`);
      const integrity = buildIntegrityConstraint(entry);
      const fetchRemote = mount.fileFetchRemote?.get(lp) ?? mount.fetchRemote;
      let res;
      try {
        res = await getOrFetchCachedContent({
          physicalKey: physKey,
          integrity,
          trustOrigin: "remote",
          forceReload: false,
          fetchRaw: async () => {
            if (typeof docText === "string") {
              const docBytes = encoder.encode(docText);
              try {
                await verifyIntegrity(docBytes, entry.sha256, entry.size, lp);
                return { bytes: docBytes };
              } catch { /* fall through to fetch or offline rejection */ }
            }
            if (shell.networkOffline === true || (shell.platform === "desktop" && !isNetworkAllowed())) {
              throw new Error(
                `Cannot export a complete offline project: remote file "${lp}" has not been downloaded and is unavailable offline.`,
              );
            }
            const got = fetchRemote
              ? await fetchRemote(url)
              : await networkFetch({ url, purpose: "file", integrity, foreground: false });
            const rawBytes = got?.bytes instanceof Uint8Array
              ? got.bytes
              : typeof got === "string"
                ? encoder.encode(got)
                : null;
            if (!rawBytes) {
              throw new Error(
                `Cannot export a complete offline project: remote file "${lp}" could not be retrieved offline.`,
              );
            }
            return { bytes: rawBytes };
          },
        });
      } catch (err) {
        const detail = err instanceof Error ? err.message : String(err);
        if (detail.includes("Cannot export a complete offline project")) throw err;
        throw new Error(
          `Cannot export a complete offline project: remote file "${lp}" (${url}) is unavailable offline (${detail}).`,
        );
      }
      await verifyIntegrity(res.bytes, entry.sha256, entry.size, lp);
      return res.bytes;
    }
    if (typeof docText === "string") return encoder.encode(docText);
    throw new Error(`Could not read "${lp}" (${wsPath}) for offline archive.`);
  };
}

/** Snapshot and assemble a Format 3 single-scope export payload before opening the Review dialog. */
async function format3DraftContents(saved, scope) {
  const { mount, kind, isMounted, activeLogicalPath } = scope;
  const manifest = mount.manifest || {};
  const manifestFiles = manifest.files || {};
  const entrySrc = entrySource(saved.source);
  const editedByFullWs = new Map();
  for (const [editPath, editText] of saved.texts.entries()) {
    const full = canonical(saved.doc ? sourcePath(saved.doc, { path: editPath }) : editPath);
    editedByFullWs.set(full, editText);
  }
  const docTextsByWs = new Map();
  for (const f of saved.doc?.files ?? []) {
    const full = canonical(sourcePath(saved.doc, f));
    if (!full.startsWith("<")) docTextsByWs.set(full, f.text);
  }
  const docFileSet = new Set(docTextsByWs.keys());

  const byLogical = new Map(); // logicalPath -> record
  const wsToLogical = new Map(); // canonical workspace path -> logicalPath
  const loosePathToLogical = new Map(); // loose canonical path -> logicalPath
  const pathDirRewrites = new Map(); // original external/global path dir -> archive PATH/<dir>
  const extraArchivePaths = [];

  const uniqueLogical = (desired) => {
    const norm = normalizeLogicalPath(desired) || "file.sp";
    if (!byLogical.has(norm)) return norm;
    const dot = norm.lastIndexOf(".") > norm.lastIndexOf("/") ? norm.lastIndexOf(".") : norm.length;
    for (let n = 2; ; n++) {
      const cand = `${norm.slice(0, dot)}-${n}${norm.slice(dot)}`;
      if (!byLogical.has(cand)) return cand;
    }
  };

  // 1. Add all files declared in the active scope's manifest (in display order).
  const orderedKeys = [
    ...(mount.fileOrder || []).filter((k) => Object.hasOwn(manifestFiles, k)),
    ...Object.keys(manifestFiles).filter((k) => !(mount.fileOrder || []).includes(k)),
  ];
  for (const lp of orderedKeys) {
    const entry = manifestFiles[lp];
    const ws = workspacePathOf(mount, lp);
    wsToLogical.set(ws, lp);
    const editedText = editedByFullWs.get(ws) ?? null;
    const docText = docTextsByWs.get(ws) ?? entrySrc?.buildContext?.files?.[ws] ?? null;
    const url = entry?.anchored_source?.kind === "remote" ? entry.anchored_source.url : undefined;
    byLogical.set(lp, {
      name: lp,
      path: ws,
      logicalPath: lp,
      fromManifest: true,
      entry,
      url,
      required: docFileSet.has(ws),
      read: mountEntryByteReader(mount, lp, entry, editedText, docText),
      requires: [],
    });
  }

  // 2. Capture any loose Session files when exporting Session scope (active loose file + loose Session items).
  const addLooseFile = (canonPath, readFn, { required = false, url = undefined, source = null } = {}) => {
    const clean = canonical(canonPath);
    if (loosePathToLogical.has(clean)) {
      const existing = byLogical.get(loosePathToLogical.get(clean));
      if (existing && required) existing.required = true;
      return loosePathToLogical.get(clean);
    }
    if (wsToLogical.has(clean)) {
      const existing = byLogical.get(wsToLogical.get(clean));
      if (existing && required) existing.required = true;
      return wsToLogical.get(clean);
    }
    const stripped = clean
      .replace(/^<temporary>\//, "temporary/")
      .replace(/^\/+/, "")
      .replace(/^[A-Za-z]:\//, "");
    const lp = uniqueLogical(stripped);
    loosePathToLogical.set(clean, lp);
    wsToLogical.set(clean, lp);
    const editedText = editedByFullWs.get(clean) ?? null;
    byLogical.set(lp, {
      name: lp,
      path: clean,
      logicalPath: lp,
      fromManifest: false,
      entry: null,
      source,
      url,
      required,
      read: async () => {
        if (typeof editedText === "string") {
          if (shell.encodeLike && !clean.startsWith("<")) {
            try { return await shell.encodeLike(clean, editedText); } catch { /* fallback UTF-8 */ }
          }
          return encoder.encode(editedText);
        }
        return bytesOf(await readFn());
      },
      requires: [],
    });
    return lp;
  };

  let activeArchiveEntry = isMounted ? activeLogicalPath : null;
  if (kind === "session") {
    if (!isMounted && saved.source) {
      const rawEntry = entryPath(saved.source, saved.doc);
      const entryReader = saved.source.temporary
        ? () => (saved.source.text ?? docTextsByWs.get(rawEntry) ?? "")
        : () => (saved.source.files?.get?.(rawEntry)?.() ?? (shell.readFile ? shell.readFile(rawEntry) : docTextsByWs.get(rawEntry)));
      activeArchiveEntry = addLooseFile(rawEntry, entryReader, {
        required: true,
        url: addressOf(rawEntry, saved.snapshot.items, saved.source) ?? undefined,
        source: saved.source,
      });
    }
    for (const item of saved.snapshot.items) {
      if (item.builtin) continue;
      if (entrySource(item.source)?.mountId && entrySource(item.source).mountId !== SESSION_MOUNT_ID) continue;
      const canon = canonical(item.path);
      if (wsToLogical.has(canon)) continue;
      const readFn = item.read ?? (shell.readFile ? () => shell.readFile(canon) : () => docTextsByWs.get(canon));
      addLooseFile(canon, readFn, {
        required: docFileSet.has(canon),
        url: addressOf(canon, saved.snapshot.items, saved.source) ?? undefined,
        source: item.source,
      });
    }
  }

  // 3. Collect unlisted files actually read in `saved.doc` (unlisted mount-local includes, external paths, L3 Global PATH).
  const groupEntries = (saved.groups || []).map((group, n) => ({
    group,
    dir: `PATH/${n + 1}-${baseName(group.dir) || "path"}`,
    prefix: group.dir.replaceAll("\\", "/").replace(/\/?$/, "/"),
  }));
  const usedGroupDirs = new Set();

  for (const f of saved.doc?.files ?? []) {
    const full = canonical(sourcePath(saved.doc, f));
    if (full.startsWith("<")) continue;
    if (wsToLogical.has(full)) {
      byLogical.get(wsToLogical.get(full)).required = true;
      continue;
    }
    const inMountLp = logicalPathFromWorkspace(mount, full);
    if (inMountLp && !byLogical.has(inMountLp)) {
      const diskPath = entrySrc?.physicalPathOf?.(full) ?? null;
      const editedText = editedByFullWs.get(full) ?? null;
      wsToLogical.set(full, inMountLp);
      byLogical.set(inMountLp, {
        name: inMountLp,
        path: full,
        logicalPath: inMountLp,
        fromManifest: false,
        entry: null,
        required: true,
        read: async () => {
          if (typeof editedText === "string") {
            if (shell.encodeLike && diskPath) {
              try { return await shell.encodeLike(diskPath, editedText); } catch { /* fallback UTF-8 */ }
            }
            return encoder.encode(editedText);
          }
          if (diskPath) {
            const sourceFor = mount.sourceFor;
            const raw = sourceFor ? await readRawFromHandle(sourceFor(diskPath), diskPath).catch(() => null) : null;
            if (raw) return raw;
            if (typeof shell.readFile === "function") {
              try { return new Uint8Array(await shell.readFile(diskPath)); } catch { /* fallback doc text */ }
            }
          }
          return encoder.encode(f.text);
        },
        requires: [],
      });
      continue;
    }
    // Check if the file came from an L3 Global PATH directory.
    const matchedGroup = groupEntries.find((g) => full.startsWith(g.prefix));
    if (matchedGroup) {
      const rest = full.slice(matchedGroup.prefix.length);
      const lp = uniqueLogical(`${matchedGroup.dir}/${rest}`);
      wsToLogical.set(full, lp);
      usedGroupDirs.add(matchedGroup.dir);
      const editedText = editedByFullWs.get(full) ?? null;
      byLogical.set(lp, {
        name: lp,
        path: full,
        logicalPath: lp,
        fromManifest: false,
        entry: null,
        required: true,
        fromGlobalPath: true,
        read: async () => {
          if (typeof editedText === "string") return encoder.encode(editedText);
          if (typeof shell.readFile === "function") {
            try { return new Uint8Array(await shell.readFile(full)); } catch { /* fallback doc text */ }
          }
          return encoder.encode(f.text);
        },
        requires: [],
      });
      continue;
    }
    // Check if the file came from an external local `paths` directory outside `mount.base` (e.g. `../ext-models`).
    let matchedExt = null;
    for (const [idx, p] of (manifest.paths || []).entries()) {
      const anchored = (p.anchored || "").replaceAll("\\", "/").replace(/\/?$/, "/");
      if (anchored && full.startsWith(anchored)) {
        const archiveDir = pathDirRewrites.get(p.path) ?? `PATH/ext-${idx + 1}-${baseName(anchored) || "ext"}`;
        pathDirRewrites.set(p.path, archiveDir);
        matchedExt = { archiveDir, rest: full.slice(anchored.length), subfolders: Boolean(p.subfolders), for: p.for_usages };
        break;
      }
    }
    if (matchedExt) {
      const lp = uniqueLogical(`${matchedExt.archiveDir}/${matchedExt.rest}`);
      wsToLogical.set(full, lp);
      if (!extraArchivePaths.some((x) => x.path === matchedExt.archiveDir)) {
        extraArchivePaths.push({ path: matchedExt.archiveDir, subfolders: matchedExt.subfolders });
      }
      byLogical.set(lp, {
        name: lp,
        path: full,
        logicalPath: lp,
        fromManifest: false,
        entry: null,
        required: true,
        read: async () => {
          const editedText = editedByFullWs.get(full) ?? null;
          if (typeof editedText === "string") return encoder.encode(editedText);
          if (typeof shell.readFile === "function") {
            try { return new Uint8Array(await shell.readFile(full)); } catch { /* fallback doc text */ }
          }
          return encoder.encode(f.text);
        },
        requires: [],
      });
      continue;
    }
    // Fallback: only Session-scope exports absorb loose Session files; L2 library exports stay strictly scoped.
    if (kind === "session") {
      addLooseFile(full, () => (shell.readFile ? shell.readFile(full) : f.text), { required: true });
    }
  }

  for (const g of groupEntries) {
    if (usedGroupDirs.has(g.dir)) {
      extraArchivePaths.push({ path: g.dir, subfolders: Boolean(g.group.subfolders) });
    }
  }

  // 4. Mark required entries, explicit redirects (including all multi-version candidates & symbols), packages, and comment links.
  const mapTargetPath = (raw) => {
    const clean = String(raw || "").replaceAll("\\", "/");
    if (clean.startsWith("/session/")) return normalizeLogicalPath(clean.slice("/session/".length));
    if (wsToLogical.has(clean)) return wsToLogical.get(clean);
    if (loosePathToLogical.has(clean)) return loosePathToLogical.get(clean);
    const norm = normalizeLogicalPath(clean);
    return byLogical.has(norm) ? norm : null;
  };

  // Wrap every reader once before scanning local metadata so preflight and ZIP writing consume the exact same verified bytes.
  for (const e of byLogical.values()) {
    const read = e.read;
    let pending;
    e.read = () => (pending ??= Promise.resolve().then(() => read()).then(bytesOf));
  }

  // Mark explicit `@USE-PACKAGE(path=...)` targets referenced by any active document file or manifest entry as required.
  const markUsePackageTargets = (ownerLp, text) => {
    if (typeof text !== "string" || !text.includes("USE-PACKAGE")) return;
    const ownerEntry = ownerLp ? manifestFiles[ownerLp] : null;
    const ownerBaseDir = ownerEntry?.base_dir ?? null;
    const ownerDir = ownerLp && ownerLp.includes("/") ? ownerLp.slice(0, ownerLp.lastIndexOf("/") + 1) : "";
    for (const rawPkgPath of extractUsePackagePaths(text)) {
      const cleanRel = rawPkgPath.replaceAll("\\", "/");
      const candidates = [
        ownerBaseDir ? mapTargetPath(`${ownerBaseDir.replace(/\/+$/, "")}/${cleanRel}`) : null,
        mapTargetPath(ownerDir ? `${ownerDir}${cleanRel}` : cleanRel),
        mapTargetPath(cleanRel),
      ];
      for (const hit of candidates) {
        if (hit && byLogical.has(hit)) {
          byLogical.get(hit).required = true;
          break;
        }
      }
    }
  };

  const docIncludesByWs = new Map();
  const docFilesList = saved.doc?.files ?? [];
  const docOutlineFiles = saved.doc?.outline?.files ?? [];
  const scannedPackageOwners = new Set();
  for (let i = 0; i < docFilesList.length; i++) {
    const f = docFilesList[i];
    const full = canonical(sourcePath(saved.doc, f));
    if (full.startsWith("<")) continue;
    const ownerLp = wsToLogical.get(full) ?? logicalPathFromWorkspace(mount, full);
    if (ownerLp) scannedPackageOwners.add(ownerLp);
    const text = editedByFullWs.get(full) ?? f.text ?? "";
    markUsePackageTargets(ownerLp, text);
    const outlineFile = docOutlineFiles[i] ?? f;
    if (Array.isArray(outlineFile?.includes) && outlineFile.includes.length) {
      const targets = [];
      for (const inc of outlineFile.includes) {
        const targetFile = docFilesList[inc.file] ?? docOutlineFiles[inc.file];
        if (targetFile) targets.push(canonical(sourcePath(saved.doc, targetFile)));
      }
      if (targets.length) docIncludesByWs.set(full, targets);
    }
  }
  // Also scan every declared `manifest.entries` file whose text is already available locally/inline
  // (without eagerly fetching unvisited remote files) so secondary entries' `@USE-PACKAGE(path=...)` packages stay locked.
  for (const ep of manifest.entries || []) {
    const norm = normalizeLogicalPath(ep);
    if (!norm || scannedPackageOwners.has(norm) || !byLogical.has(norm)) continue;
    const rec = byLogical.get(norm);
    let text = editedByFullWs.get(rec.path)
      ?? docTextsByWs.get(rec.path)
      ?? (rec.entry?.source?.kind === "text" ? rec.entry.source.text : null);
    if (typeof text !== "string" && rec.entry?.anchored_source?.kind !== "remote") {
      try {
        text = archiveText(await rec.read());
      } catch { text = null; }
    }
    if (typeof text === "string") markUsePackageTargets(norm, text);
  }
  for (const regPath of entrySrc?.buildContext?.registered_packages || []) {
    const mapped = mapTargetPath(canonical(regPath));
    if (mapped && byLogical.has(mapped)) byLogical.get(mapped).required = true;
  }

  if (activeArchiveEntry && byLogical.has(activeArchiveEntry)) {
    byLogical.get(activeArchiveEntry).required = true;
  }
  for (const ep of manifest.entries || []) {
    const norm = normalizeLogicalPath(ep);
    if (byLogical.has(norm)) byLogical.get(norm).required = true;
  }
  const shown = shownPath(saved.doc);
  const shownLogical = shown ? (wsToLogical.get(shown) ?? logicalPathFromWorkspace(mount, shown)) : null;
  if (shownLogical && byLogical.has(shownLogical)) byLogical.get(shownLogical).required = true;

  for (const target of collectRedirectTargetPaths(manifest.redirects, mapTargetPath)) {
    if (byLogical.has(target)) byLogical.get(target).required = true;
  }
  for (const poolLp of manifest.pool || []) {
    const norm = normalizeLogicalPath(poolLp);
    if (byLogical.has(norm) && /\.rnl$/i.test(norm)) byLogical.get(norm).required = true;
  }

  // Snapshot active session overrides for this scope (so toggling `#include-overrides` uses frozen rules).
  const liveOverrides = mountStore.getMountOverrides(mount.mountId);
  const frozenOverrides = new Map();
  if (liveOverrides && liveOverrides.size > 0) {
    for (const [callerKey, table] of liveOverrides.entries()) {
      const cloned = JSON.parse(JSON.stringify(table));
      frozenOverrides.set(callerKey, cloned);
      // Ensure override targets belonging to this scope are present in the file table.
      for (const target of collectRedirectTargetPaths(cloned, mapTargetPath)) {
        if (byLogical.has(target)) {
          // Keep reachable in selection; required when overrides are included.
          byLogical.get(target).overrideTarget = true;
        }
      }
    }
  }

  for (const [lp, rec] of byLogical.entries()) {
    const deps = new Set();
    if (rec.entry?.symbol) {
      const sym = mapTargetPath(rec.entry.symbol);
      if (sym && sym !== lp && byLogical.has(sym)) deps.add(sym);
    }
    for (const target of collectRedirectTargetPaths(rec.entry?.redirects, mapTargetPath)) {
      if (target !== lp && byLogical.has(target)) deps.add(target);
    }
    if (isCommentFile(baseName(lp))) {
      let resolvedOwner = false;
      const docTargets = docIncludesByWs.get(rec.path);
      if (docTargets?.length) {
        for (const targetWs of docTargets) {
          const targetLp = mapTargetPath(targetWs);
          if (targetLp && targetLp !== lp && byLogical.has(targetLp)) {
            deps.add(targetLp);
            resolvedOwner = true;
          }
        }
      }
      if (!resolvedOwner && saved.snapshot?.resolvedComments?.has(rec.path)) {
        for (const targetWs of saved.snapshot.resolvedComments.get(rec.path)) {
          const targetLp = mapTargetPath(targetWs);
          if (targetLp && targetLp !== lp && byLogical.has(targetLp)) {
            deps.add(targetLp);
            resolvedOwner = true;
          }
        }
      }
      if (!resolvedOwner && typeof shell.commentTargets === "function") {
        let textForLookup = editedByFullWs.get(rec.path)
          ?? docTextsByWs.get(rec.path)
          ?? (rec.entry?.source?.kind === "text" ? rec.entry.source.text : null);
        // For local or in-memory (non-remote) comment files not yet opened in `saved.doc`,
        // read their memoized bytes so actual `.include` ownership wins over filename guesses
        // without triggering eager network fetches on unvisited remote comment files.
        if (typeof textForLookup !== "string" && rec.entry?.anchored_source?.kind !== "remote") {
          try { textForLookup = archiveText(await rec.read()); }
          catch { textForLookup = null; }
        }
        if (typeof textForLookup === "string") {
          try {
            const targets = await shell.commentTargets(rec.path, textForLookup, rec.entry?.format ?? null);
            for (const rawTarget of targets || []) {
              const targetLp = mapTargetPath(canonical(rawTarget));
              if (targetLp && targetLp !== lp && byLogical.has(targetLp)) {
                deps.add(targetLp);
                resolvedOwner = true;
              }
            }
          } catch { /* fall back to filename candidates below */ }
        }
      }
      if (!resolvedOwner) {
        const dir = lp.includes("/") ? lp.slice(0, lp.lastIndexOf("/") + 1) : "";
        for (const cand of sourcesOf(baseName(lp))) {
          const ownerLp = normalizeLogicalPath(dir + cand.source);
          if (ownerLp !== lp && byLogical.has(ownerLp)) {
            deps.add(ownerLp);
            break;
          }
        }
      }
    }
    if (deps.size) rec.requires = [...deps];
  }

  const entries = [...byLogical.values()];
  if (!entries.length) throw new Error(m("Open a netlist first."));
  if (!activeArchiveEntry || !byLogical.has(activeArchiveEntry)) activeArchiveEntry = entries[0].name;
  byLogical.get(activeArchiveEntry).required = true;

  // Assign portable ZIP member names once (distinct even case-insensitively).
  const members = archiveNames([PROJECT_MANIFEST, ...entries.map((e) => e.name)]).slice(1);
  entries.forEach((e, k) => { e.member = members[k]; });

  const pool = [];
  const seenPool = new Set();
  for (const p of manifest.pool || []) {
    const norm = normalizeLogicalPath(p);
    if (byLogical.has(norm) && !seenPool.has(norm)) { seenPool.add(norm); pool.push(norm); }
  }
  for (const e of entries) {
    if ((e.fromGlobalPath || (kind === "session" && !e.fromManifest)) && !seenPool.has(e.name)) {
      seenPool.add(e.name);
      pool.push(e.name);
    }
  }

  const formats = {};
  for (const e of entries) {
    const chosen = saved.snapshot.chosenFormat(e.path, e.url, e.source ?? saved.source);
    const fmt = chosen || e.entry?.format || null;
    if (fmt) formats[e.name] = fmt;
  }

  // Capture current effective autoInclude / includeStd for this scope.
  const effectiveAutoInclude = typeof entrySrc?.buildContext?.auto_include === "boolean"
    ? entrySrc.buildContext.auto_include
    : saved.autoInclude;
  const effectiveIncludeStd = typeof entrySrc?.buildContext?.include_std === "boolean"
    ? entrySrc.buildContext.include_std
    : saved.standard;

  return {
    format3: true,
    entries,
    entry: activeArchiveEntry,
    pool,
    formats,
    level: saved.level,
    file: shownLogical && shownLogical !== activeArchiveEntry ? shownLogical : null,
    paths: extraArchivePaths,
    settings: { autoInclude: effectiveAutoInclude },
    standard: effectiveIncludeStd,
    name: stem(manifest.id || activeArchiveEntry),
    hasOverrides: frozenOverrides.size > 0,
    scope: {
      mountId: mount.mountId,
      kind,
      isMounted,
      manifest: JSON.parse(JSON.stringify(manifest)),
      manifestBase: mount.base || "",
      fileOrder: [...(mount.fileOrder || [])],
      overrides: frozenOverrides,
      wsToLogical,
      loosePathToLogical,
      pathDirRewrites,
      extraArchivePaths,
      originalOutline: saved.doc?.outline ?? null,
      originalBindings: entrySrc?.buildContext?.bindings ?? [],
      originalBuildContext: entrySrc?.buildContext ?? null,
    },
  };
}

/** Build, validate via Rust, and verify in memory a Format 3 single-scope offline ZIP archive. */
async function prepareFormat3Archive(contents, writeDisplay, { includeOverrides = false } = {}) {
  const { scope } = contents;
  const selectedSet = new Set(contents.entries.map((e) => e.name));
  const files = [];
  let totalSize = 0;
  const limit = shell.projectLimits?.projectBytes;

  for (const e of contents.entries) {
    let bytes;
    try {
      bytes = await e.read();
    } catch (error) {
      throw new Error(error instanceof Error ? error.message : `${e.name}: ${error}`);
    }
    totalSize += bytes.length;
    if (limit && totalSize > limit) throw new Error(m("The project is too large to save in this viewer."));
    const sha256 = await sha256Hex(bytes);
    files.push({
      path: e.name,
      member: e.member,
      bytes,
      sha256,
      size: bytes.length,
      url: e.url,
    });
  }

  const fileByPath = new Map(files.map((f) => [f.path, f]));
  const mapTargetPath = (raw) => {
    const clean = String(raw || "").replaceAll("\\", "/");
    if (clean.startsWith("/session/")) return normalizeLogicalPath(clean.slice("/session/".length));
    if (scope.wsToLogical.has(clean)) return scope.wsToLogical.get(clean);
    if (scope.loosePathToLogical.has(clean)) return scope.loosePathToLogical.get(clean);
    return normalizeLogicalPath(clean);
  };

  // Start from clean Format 3 serialization of the scope's manifest.
  const baseJson = serializeManifestForJson(scope.manifest, {
    fileOrder: scope.fileOrder,
    includeOrder: false,
    manifestBase: scope.manifestBase,
  });

  const remapPathList = (pathList) => {
    if (!Array.isArray(pathList) || !pathList.length) return [];
    const out = [];
    const seen = new Set();
    for (const item of pathList) {
      const raw = typeof item === "string" ? item : item?.path;
      if (typeof raw !== "string") continue;
      const rewritten = scope.pathDirRewrites.get(raw) ?? raw;
      if (!isArchiveSafeRelPath(rewritten)) continue;
      const normalized = rewritten ? normalizeLogicalPath(rewritten) : "";
      const key = JSON.stringify([normalized, Boolean(item?.subfolders), item?.for ?? null]);
      if (seen.has(key)) continue;
      seen.add(key);
      if (typeof item === "string") {
        out.push(normalized);
      } else {
        const entry = { path: normalized };
        if (item.subfolders) entry.subfolders = true;
        if (Array.isArray(item.for) && item.for.length) entry.for = item.for.slice();
        out.push(entry);
      }
    }
    return out;
  };

  const outManifest = {
    format: 3,
    kind: scope.kind,
  };
  if (baseJson.id) outManifest.id = baseJson.id;
  if (baseJson.name) outManifest.name = baseJson.name;
  if (baseJson.meta && Object.keys(baseJson.meta).length) outManifest.meta = baseJson.meta;

  // Preserve ALL exported entries with the active shown entry first so reopening restores it immediately.
  const exportedEntries = [contents.entry];
  for (const ep of baseJson.entries || []) {
    const norm = normalizeLogicalPath(ep);
    if (selectedSet.has(norm) && !exportedEntries.includes(norm)) exportedEntries.push(norm);
  }
  outManifest.entries = exportedEntries;

  if (Array.isArray(baseJson.leaves) && baseJson.leaves.length) outManifest.leaves = baseJson.leaves.slice();

  const exportedPool = contents.pool.filter((p) => selectedSet.has(p));
  if (exportedPool.length) outManifest.pool = exportedPool;

  const combinedPaths = remapPathList([...(baseJson.paths || []), ...(contents.paths || [])]);
  if (combinedPaths.length) outManifest.paths = combinedPaths;

  const topRedirects = remapJsonRedirects(baseJson.redirects, mapTargetPath, selectedSet, "scope redirects");
  if (topRedirects) outManifest.redirects = topRedirects;

  // Build `files` map with `member`, `sha256`, `size`, informational `https://` `src`, and remapped rules.
  const outFiles = {};
  const orderedSelected = [
    ...contents.entries.map((e) => e.name),
  ];
  for (const lp of orderedSelected) {
    const f = fileByPath.get(lp);
    const orig = baseJson.files?.[lp] ? { ...baseJson.files[lp] } : {};
    delete orig.text;
    delete orig.src;
    delete orig.originUrl;
    const entryOut = {
      member: f.member,
      ...(f.url && /^https:\/\//i.test(f.url) ? { src: f.url } : {}),
      sha256: f.sha256,
      size: f.size,
    };
    if (typeof orig.baseDir === "string" && isArchiveSafeRelPath(orig.baseDir)) {
      entryOut.baseDir = orig.baseDir ? normalizeLogicalPath(orig.baseDir) : "";
    }
    const fmt = contents.formats[lp] || orig.format;
    if (fmt) entryOut.format = fmt;
    if (Array.isArray(orig.definitions)) entryOut.definitions = orig.definitions.slice();
    if (orig.symbol) {
      const sym = mapTargetPath(orig.symbol);
      if (!sym || !selectedSet.has(sym)) {
        throw new Error(`Cannot export: "${lp}" references symbol "${orig.symbol}", which is not selected.`);
      }
      entryOut.symbol = sym;
    }
    if (orig.label) entryOut.label = orig.label;
    const entryPaths = remapPathList(orig.paths);
    if (entryPaths.length) entryOut.paths = entryPaths;
    const entryRedirects = remapJsonRedirects(orig.redirects, mapTargetPath, selectedSet, `"${lp}"`);
    if (entryRedirects) entryOut.redirects = entryRedirects;
    outFiles[lp] = entryOut;
  }

  // Optionally bake active session temporary overrides into the exported manifest.
  if (includeOverrides && scope.overrides?.size) {
    for (const [callerKey, table] of scope.overrides.entries()) {
      const callerLp = mapTargetPath(callerKey);
      if (!callerLp || !Object.hasOwn(outFiles, callerLp)) continue;
      const merged = mergeOverridesIntoJsonRedirects(
        outFiles[callerLp].redirects,
        table,
        mapTargetPath,
        selectedSet,
        `"${callerLp}"`,
      );
      if (merged) outFiles[callerLp].redirects = merged;
    }
  }

  outManifest.files = outFiles;
  const actualKeyOrder = Object.keys(outFiles);
  if (orderedSelected.some((k, i) => actualKeyOrder[i] !== k) || Array.isArray(baseJson.order)) {
    outManifest.order = orderedSelected.slice();
  }

  const outConfig = {};
  if (contents.file && selectedSet.has(contents.file)) outConfig.file = contents.file;
  if (contents.level) outConfig.level = contents.level;
  outConfig.autoInclude = Boolean(contents.settings.autoInclude);
  outConfig.includeStd = Boolean(contents.standard);
  if (writeDisplay) {
    const disp = currentDisplay();
    if (disp && Object.keys(disp).length) outConfig.display = disp;
  }
  outManifest.config = outConfig;

  // Validate the generated Format 3 archive manifest through the single-authority Rust engine.
  const jsonText = `${JSON.stringify(outManifest, null, 2)}\n`;
  const parsedArchive = await parseManifestViaRust({ input: jsonText, origin: "archive", archiveId: 0 });

  // Pre-export in-memory reopen verification on the final archive bytes!
  if (shell.projectOutline) {
    const verifyStore = createMountStore();
    const verifyMount = verifyStore.mountLibrary({
      manifest: parsedArchive,
      origin: "archive",
      base: "",
      archiveId: 0,
    });
    const verifyCompiled = await verifyStore.compileBuildContext(verifyMount.mountId, contents.entry, {
      globalPaths: [],
      autoIncludeDefault: outConfig.autoInclude,
      includeStdDefault: outConfig.includeStd,
    });
    const archiveTexts = {};
    for (const f of files) {
      archiveTexts[workspacePathOf(verifyMount, f.path)] = archiveText(f.bytes);
    }
    const verifyEntryWs = workspacePathOf(verifyMount, contents.entry);
    const afterOutline = await shell.projectOutline({
      entry: verifyEntryWs,
      files: archiveTexts,
      pool: verifyCompiled.buildContext.pool,
      formats: verifyCompiled.formats,
      buildContext: { ...verifyCompiled.buildContext, files: archiveTexts },
    }, {
      autoInclude: verifyCompiled.buildContext.auto_include,
      includeStd: verifyCompiled.buildContext.include_std,
    });

    const afterNameOf = (f) => {
      const full = canonical(sourcePath(afterOutline, f));
      return logicalPathFromWorkspace(verifyMount, full) ?? full;
    };
    const mapAfterPath = (p) => logicalPathFromWorkspace(verifyMount, canonical(p)) ?? canonical(p);

    // Verify every `@USE-PACKAGE(path=...)` target declared in the files read by an outline exists in the archive.
    const checkUsePackagePathsPresent = (entryLabel, outlineObj) => {
      for (const f of outlineObj.files || []) {
        const full = canonical(sourcePath(outlineObj, f));
        const text = archiveTexts[full];
        if (typeof text !== "string" || !text.includes("USE-PACKAGE")) continue;
        const ownerLp = logicalPathFromWorkspace(verifyMount, full);
        const ownerBase = ownerLp ? parsedArchive.files?.[ownerLp]?.base_dir : null;
        const ownerDir = ownerLp && ownerLp.includes("/") ? ownerLp.slice(0, ownerLp.lastIndexOf("/") + 1) : "";
        for (const rawPkgPath of extractUsePackagePaths(text)) {
          const cleanRel = rawPkgPath.replaceAll("\\", "/");
          const candidates = [
            ownerBase ? normalizeLogicalPath(`${ownerBase.replace(/\/+$/, "")}/${cleanRel}`) : null,
            normalizeLogicalPath(ownerDir ? `${ownerDir}${cleanRel}` : cleanRel),
            normalizeLogicalPath(cleanRel),
          ].filter(Boolean);
          if (!candidates.some((c) => selectedSet.has(c))) {
            throw new Error(`Cannot export a complete offline project: entry "${entryLabel}" requires package "${rawPkgPath}", which is missing from the archive.`);
          }
        }
      }
    };

    if (includeOverrides || !(scope.overrides?.size > 0)) {
      // Compare against the captured live outline, redirect rules, and bindings (exact match including overrides).
      if (scope.originalOutline) {
        const beforeNameOf = (f, i) => {
          if (!i) return contents.entry;
          const full = canonical(sourcePath(scope.originalOutline, f));
          return scope.wsToLogical.get(full) ?? full;
        };
        const mapBeforePath = (p) => {
          const full = canonical(p);
          return scope.wsToLogical.get(full) ?? full;
        };
        verifyFormat3Reading({
          beforeOutline: scope.originalOutline,
          afterOutline,
          beforeNameOf,
          afterNameOf,
          expectedBindings: scope.originalBindings,
          actualBindings: verifyCompiled.buildContext.bindings,
          expectedIncludeRedirects: scope.originalBuildContext?.include_redirects ?? null,
          actualIncludeRedirects: scope.originalBuildContext ? verifyCompiled.buildContext.include_redirects : null,
          expectedPackageRedirects: scope.originalBuildContext?.package_redirects ?? null,
          actualPackageRedirects: scope.originalBuildContext ? verifyCompiled.buildContext.package_redirects : null,
          mapBeforePath,
          mapAfterPath,
        });
      } else {
        const errDiag = (afterOutline.diagnostics || []).find((d) => d.severity === "error");
        if (errDiag) throw new Error(`Cannot export a complete offline project: ${errDiag.message}`);
      }
      checkUsePackagePathsPresent(contents.entry, afterOutline);
    } else {
      // User opted NOT to include session overrides: verify the un-overridden archive cleanly
      // matches the base scope compiled without session overrides (with zero errors).
      const baseStore = createMountStore();
      const baseMount = baseStore.mountLibrary({
        manifest: scope.manifest,
        origin: "archive",
        base: "",
        archiveId: 0,
      });
      if (Object.hasOwn(scope.manifest.files || {}, contents.entry)) {
        const baseCompiled = await baseStore.compileBuildContext(baseMount.mountId, contents.entry, {
          globalPaths: [],
          autoIncludeDefault: outConfig.autoInclude,
          includeStdDefault: outConfig.includeStd,
        });
        const baseTexts = {};
        for (const f of files) {
          baseTexts[workspacePathOf(baseMount, f.path)] = archiveText(f.bytes);
        }
        const baseEntryWs = workspacePathOf(baseMount, contents.entry);
        const beforeOutline = await shell.projectOutline({
          entry: baseEntryWs,
          files: baseTexts,
          pool: baseCompiled.buildContext.pool,
          formats: baseCompiled.formats,
          buildContext: { ...baseCompiled.buildContext, files: baseTexts },
        }, {
          autoInclude: baseCompiled.buildContext.auto_include,
          includeStd: baseCompiled.buildContext.include_std,
        });
        const beforeNameOf = (f) => {
          const full = canonical(sourcePath(beforeOutline, f));
          return logicalPathFromWorkspace(baseMount, full) ?? full;
        };
        const mapBeforePath = (p) => logicalPathFromWorkspace(baseMount, canonical(p)) ?? canonical(p);
        verifyFormat3Reading({
          beforeOutline,
          afterOutline,
          beforeNameOf,
          afterNameOf,
          expectedBindings: baseCompiled.buildContext.bindings,
          actualBindings: verifyCompiled.buildContext.bindings,
          expectedIncludeRedirects: baseCompiled.buildContext.include_redirects,
          actualIncludeRedirects: verifyCompiled.buildContext.include_redirects,
          expectedPackageRedirects: baseCompiled.buildContext.package_redirects,
          actualPackageRedirects: verifyCompiled.buildContext.package_redirects,
          mapBeforePath,
          mapAfterPath,
        });
      } else {
        const errDiag = (afterOutline.diagnostics || []).find((d) => d.severity === "error");
        if (errDiag) throw new Error(`Cannot export a complete offline project: ${errDiag.message}`);
      }
      checkUsePackagePathsPresent(contents.entry, afterOutline);
    }

    // Full offline guard across EVERY exported entry in `outManifest.entries` (not just the active entry).
    const secondaryEntries = (outManifest.entries || []).filter((ep) => ep !== contents.entry);
    for (const secEntry of secondaryEntries) {
      const secCompiled = await verifyStore.compileBuildContext(verifyMount.mountId, secEntry, {
        globalPaths: [],
        autoIncludeDefault: outConfig.autoInclude,
        includeStdDefault: outConfig.includeStd,
      });
      const secEntryWs = workspacePathOf(verifyMount, secEntry);
      const secOutline = await shell.projectOutline({
        entry: secEntryWs,
        files: archiveTexts,
        pool: secCompiled.buildContext.pool,
        formats: secCompiled.formats,
        buildContext: { ...secCompiled.buildContext, files: archiveTexts },
      }, {
        autoInclude: secCompiled.buildContext.auto_include,
        includeStd: secCompiled.buildContext.include_std,
      });
      const secErr = (secOutline.diagnostics || []).find((d) => d.severity === "error");
      if (secErr) {
        throw new Error(`Cannot export a complete offline project: entry "${secEntry}" failed verification (${secErr.message}).`);
      }
      checkUsePackagePathsPresent(secEntry, secOutline);
    }
  }

  return { name: contents.name, files, manifest: outManifest };
}

function sanitizeLocalSegment(seg) {
  return seg.startsWith(".") ? `_dot_${seg.slice(1) || "hidden"}` : seg;
}

/**
 * Map verified archive member paths onto Rust-valid non-hidden local disk relative paths
 * (so legal logical paths like `.packages/foo.rnl` extract safely without touching hidden
 * segments on disk while keeping their original logical path inside `manifest.files`).
 */
function mapArchiveMembersToSafeLocalPaths(memberByLp) {
  const diskRelByLp = new Map();
  const usedLower = new Set();
  const dirPrefixMap = new Map();

  const makeUnique = (candidate) => {
    const clean = normalizeLogicalPath(candidate);
    if (!usedLower.has(clean.toLowerCase())) {
      usedLower.add(clean.toLowerCase());
      return clean;
    }
    const slash = clean.lastIndexOf("/");
    const dot = clean.lastIndexOf(".") > slash ? clean.lastIndexOf(".") : clean.length;
    for (let n = 2; ; n++) {
      const next = `${clean.slice(0, dot)}-${n}${clean.slice(dot)}`;
      if (!usedLower.has(next.toLowerCase())) {
        usedLower.add(next.toLowerCase());
        return next;
      }
    }
  };

  for (const [lp, rawMember] of memberByLp.entries()) {
    const member = normalizeLogicalPath(rawMember || lp);
    const segs = member.split("/");
    if (!segs.some((s) => s.startsWith("."))) {
      diskRelByLp.set(lp, makeUnique(member));
      continue;
    }
    const safeSegs = segs.map(sanitizeLocalSegment);
    for (let i = 1; i < segs.length; i++) {
      const origDir = segs.slice(0, i).join("/");
      const safeDir = safeSegs.slice(0, i).join("/");
      if (origDir !== safeDir && !dirPrefixMap.has(origDir)) {
        dirPrefixMap.set(origDir, safeDir);
      }
    }
    diskRelByLp.set(lp, makeUnique(safeSegs.join("/")));
  }

  const mapDirPath = (rawDir) => {
    if (typeof rawDir !== "string") return rawDir;
    const trimmed = rawDir.replaceAll("\\", "/").replace(/^\.\//, "").replace(/\/+$/, "");
    if (!trimmed || trimmed === ".") return rawDir;
    if (dirPrefixMap.has(trimmed)) return dirPrefixMap.get(trimmed);
    const parts = trimmed.split("/");
    if (!parts.some((s) => s.startsWith("."))) return rawDir;
    return parts.map(sanitizeLocalSegment).join("/");
  };

  return { diskRelByLp, mapDirPath };
}

function remapLocalPathEntries(list, mapDirPath) {
  if (!Array.isArray(list)) return list;
  return list.map((item) => {
    if (typeof item === "string") return mapDirPath(item);
    if (item && typeof item === "object" && typeof item.path === "string") {
      return { ...item, path: mapDirPath(item.path) };
    }
    return item;
  });
}

/**
 * Build an editable local Format 3 manifest JSON for Desktop/Local extraction.
 * Always writes explicit `entry.src = diskRel` for every file so Rust merge's `replaces_physical`
 * triggers unconditionally and never inherits an earlier project's physical source.
 */
function localEditableManifestFromArchive(rawJson, diskRelByLp, mapDirPath = (p) => p) {
  const out = JSON.parse(JSON.stringify(rawJson));
  if (Array.isArray(out.paths)) out.paths = remapLocalPathEntries(out.paths, mapDirPath);
  if (out.files && typeof out.files === "object") {
    for (const [lp, entry] of Object.entries(out.files)) {
      if (!entry || typeof entry !== "object") continue;
      delete entry.member;
      delete entry.sha256;
      delete entry.size;
      delete entry.src;
      delete entry.originUrl;
      const norm = normalizeLogicalPath(lp);
      const diskRel = diskRelByLp.get(norm) ?? norm;
      entry.src = diskRel;
      if (typeof entry.baseDir === "string" && entry.baseDir) entry.baseDir = mapDirPath(entry.baseDir);
      if (Array.isArray(entry.paths)) entry.paths = remapLocalPathEntries(entry.paths, mapDirPath);
    }
  }
  return `${JSON.stringify(out, null, 2)}\n`;
}

/** Ensure every archive file entry explicitly declares `member` so Web session merges always trigger `replaces_physical`. */
function archiveManifestWithExplicitMembers(rawJson, memberByLp) {
  const out = JSON.parse(JSON.stringify(rawJson));
  if (out.files && typeof out.files === "object") {
    for (const [lp, entry] of Object.entries(out.files)) {
      if (!entry || typeof entry !== "object") continue;
      const norm = normalizeLogicalPath(lp);
      const member = memberByLp.get(norm);
      if (member) entry.member = member;
    }
  }
  return `${JSON.stringify(out, null, 2)}\n`;
}

/**
 * Transactionally clear the existing Session (leaves, metadata, trust, layers, files, and
 * Session overrides) while preserving all mounted L2 libraries and their overrides, then load
 * the incoming Session archive cleanly with full rollback on error.
 */
async function replaceSessionWithArchiveLayer(mergeOpts) {
  const prevSnap = mountStore.snapshot();
  const cleanSnap = mountStore.snapshot();
  cleanSnap.session = createMountStore().snapshot().session;
  cleanSnap.overrides.delete(SESSION_MOUNT_ID);
  mountStore.restore(cleanSnap);
  try {
    return await mountStore.mergeSessionLayer({
      ...mergeOpts,
      mergeManifests: mergeManifestsViaRust,
    });
  } catch (err) {
    mountStore.restore(prevSnap);
    throw err;
  }
}

/** Open a Format 3 ZIP archive (in-memory offline archive on Web; extracted editable local working copy on Desktop/Local). */
async function openFormat3Project(picked, archive, rawManifestText, json, limits) {
  const declaredTotal = Object.values(json.files || {}).reduce(
    (sum, f) => sum + (f && typeof f === "object" ? (Number(f.size) || 0) : 0),
    0,
  );
  if (limits?.projectBytes && declaredTotal > limits.projectBytes) {
    const mb = (bytes) => Math.ceil(bytes / (1024 * 1024));
    throw new Error(m`The project holds ${mb(declaredTotal)} MB, more than this page opens (${mb(limits.projectBytes)} MB). Open it in the desktop viewer.`);
  }
  const archiveId = ++nextProjectArchiveId;
  const parsedArchive = await parseManifestViaRust({ input: rawManifestText, origin: "archive", archiveId });

  // Strictly verify every archive member exists and matches its declared byte size and SHA-256 BEFORE extracting or mounting.
  const memberBytes = new Map();
  const memberByLp = new Map();
  let actualTotal = 0;
  for (const [lp, entry] of Object.entries(parsedArchive.files || {})) {
    const member = entry.anchored_source?.member ?? entry.source?.member ?? lp;
    const zipped = archive.get(member);
    if (!zipped) throw new Error(m`${member} is missing or has a different size in the archive.`);
    if (typeof entry.size === "number" && zipped.size !== entry.size) {
      throw new Error(m`${member} is missing or has a different size in the archive.`);
    }
    const bytes = await zipped.read();
    actualTotal += bytes.byteLength;
    if (limits?.projectBytes && actualTotal > limits.projectBytes) {
      const mb = (bytes) => Math.ceil(bytes / (1024 * 1024));
      throw new Error(m`The project holds ${mb(actualTotal)} MB, more than this page opens (${mb(limits.projectBytes)} MB). Open it in the desktop viewer.`);
    }
    await verifyIntegrity(bytes, entry.sha256, entry.size, member);
    memberBytes.set(lp, bytes);
    memberByLp.set(lp, member);
  }

  const primaryEntry = parsedArchive.entries?.[0] ?? Object.keys(parsedArchive.files || {})[0];
  if (!primaryEntry) throw new Error("The project manifest has no entry file.");
  const kind = parsedArchive.kind || "session";

  // Pre-compute non-hidden safe local paths and pre-validate BEFORE prompting or writing any file on Desktop/Local.
  let localPlan = null;
  if (shell.platform === "desktop") {
    const { diskRelByLp, mapDirPath } = mapArchiveMembersToSafeLocalPaths(memberByLp);
    const localText = localEditableManifestFromArchive(json, diskRelByLp, mapDirPath);
    await parseManifestViaRust({ input: localText, origin: "local", base: "/preflight" });
    localPlan = { diskRelByLp, localText };
  }

  if (!(await confirmLeave(m("open a project")))) return;

  let mounted;
  let oneShotConfig = null;
  let effectiveManifest = parsedArchive;

  if (shell.platform === "desktop") {
    const { diskRelByLp, localText } = localPlan;
    // Pass the exact resolved disk paths as a separate 4th argument (never via untrusted manifest JSON fields).
    const extractPaths = [...diskRelByLp.values()];
    const root = await shell.projectRoot(picked, json, archive, extractPaths);
    if (!root) return;
    const rootBase = root.replace(/\/+$/, "");

    // Validate the final local manifest against `rootBase` BEFORE writing a single byte.
    const localParsed = await parseManifestViaRust({ input: localText, origin: "local", base: rootBase });

    const bytesMap = {};
    for (const [lp, bytes] of memberBytes.entries()) {
      bytesMap[root + diskRelByLp.get(lp)] = bytes;
    }
    const extracted = await shell.projectSource({
      entry: root + diskRelByLp.get(primaryEntry),
      bytes: bytesMap,
      pool: (parsedArchive.pool || []).filter((lp) => diskRelByLp.has(lp)).map((lp) => root + diskRelByLp.get(lp)),
    }, picked);
    const sourceFor = extracted?.sourceFor
      ?? (shell.sourceForPath && extracted?.source ? (p) => shell.sourceForPath(extracted.source, p) : null);
    if (kind === "library") {
      effectiveManifest = localParsed;
      mounted = mountStore.mountLibrary({
        manifest: localParsed,
        rawJson: localText,
        origin: "local",
        base: rootBase,
        name: picked.name,
        sourceFor,
      });
    } else {
      const res = await replaceSessionWithArchiveLayer({
        input: localText,
        origin: "local",
        base: rootBase,
        sourceFor,
      });
      mounted = res.mount;
      effectiveManifest = res.manifest;
      oneShotConfig = res.oneShotConfig;
    }
  } else {
    // Web: keep archive strictly in memory with `offline-archive` isolation (never fetches remote URLs or local disk).
    const readers = new Map([...memberBytes.entries()].map(([lp, bytes]) => [lp, () => bytes]));
    const explicitArchiveText = archiveManifestWithExplicitMembers(json, memberByLp);
    if (kind === "library") {
      mounted = mountStore.mountLibrary({
        manifest: parsedArchive,
        rawJson: explicitArchiveText,
        origin: "archive",
        base: "",
        archiveId,
        name: picked.name,
        readers,
      });
    } else {
      const res = await replaceSessionWithArchiveLayer({
        input: explicitArchiveText,
        origin: "archive",
        base: "",
        archiveId,
        readers,
      });
      mounted = res.mount;
      effectiveManifest = res.manifest;
      oneShotConfig = res.oneShotConfig;
    }
  }

  setSidebar(true);
  setPane("files");
  const opened = await openMountEntry(mounted.mountId, primaryEntry, {
    confirmed: true,
    navigateLocation: kind === "library",
    promptDisplay: kind === "library",
    configOverride: kind === "session" ? oneShotConfig : null,
  });

  if (kind === "session") {
    mountStore.consumeSessionOneShotConfig();
    if (opened && oneShotConfig) {
      const targetFile = oneShotConfig.file ? workspacePathOf(mounted, normalizeLogicalPath(oneShotConfig.file)) : null;
      if (oneShotConfig.level || targetFile) {
        await showLevel(oneShotConfig.level || "(top)", targetFile);
      }
      if (oneShotConfig.display && Object.keys(oneShotConfig.display).length) {
        const wsPaths = new Set(Object.keys(effectiveManifest.files || {}).map((lp) => workspacePathOf(mounted, lp)));
        await offerDisplay(oneShotConfig.display, picked.name, oneShotConfig.display_ignored || [], (p) => wsPaths.has(p));
      }
    }
  }
}

async function bytesOf(value) {
  if (value == null) throw new Error("The file could not be read.");
  if (typeof value === "string") return encoder.encode(value);
  if (value instanceof Blob) return new Uint8Array(await value.arrayBuffer());
  return value instanceof Uint8Array ? value : new Uint8Array(value);
}

/**
 * The reader of a Library file whose text, an edit's, is written in the encoding of the file on the desktop's disk
 * (`shell.encodeLike`: Latin-1, UTF-8 with or without its byte order mark, as Save keeps it); a file's own bytes are
 * kept as they are. Text that has no file on disk, or that its encoding cannot hold, is written in UTF-8.
 */
function inOwnEncoding(file) {
  return async () => {
    const value = await file.read();
    if (typeof value !== "string" || file.path.startsWith("<")) return value;
    try { return await shell.encodeLike(file.path, value); } catch { return value; }
  };
}

/** The level shown, as a manifest names it: a subcircuit's name, or "(top)". */
function levelName() {
  const level = doc?.levels[current];
  return level?.kind === "subckt" ? level.title : "(top)";
}

/**
 * The file shown, as the Library names it, when it is not the entry: a file read alone in the context of its entry
 * (per-file loading), which a project opens in that context again; null otherwise.
 */
function shownPath(doc) {
  const shown = doc?.file ? doc.files.find((f) => f.path === doc.file) : null;
  return shown && shown !== doc.files[0] ? canonical(sourcePath(doc, shown)) : null;
}

/** The path of the file the document shown was read from, as the Library names it. */
function entryPath(source, doc) {
  if (doc?.files[0]) {
    if (source?.temporary) return `<temporary>/${source.name || "clipboard.sp"}`;
    return canonical(sourcePath(doc, doc.files[0]));
  }
  return canonical(source.path || `/${source.name}`);
}

/**
 * The names the Library's files have in the archive, relative: the web's are rooted in its workspace
 * already; the desktop's lose the directory all of them are in, so that includes between them, `..`
 * among them, resolve where the project is opened. A file on another drive keeps its drive's name.
 */
function relativeNames(paths) {
  if (shell.platform !== "desktop") return paths;
  const same = (a, b) => (shell.formatKey ? shell.formatKey(a) === shell.formatKey(b) : a === b);
  let common = null;
  for (const path of paths) {
    if (path.startsWith("<")) continue;
    const dir = path.split("/").slice(0, -1);
    if (common === null) { common = dir; continue; }
    let k = 0;
    while (k < common.length && k < dir.length && same(common[k], dir[k])) k++;
    common = common.slice(0, k);
  }
  const depth = common?.length ?? 0;
  return paths.map((path) => (path.startsWith("<") ? path : path.split("/").slice(depth).join("/")));
}

const unverified = () => new Error(m("The project dependencies could not be verified. Check the draft and try again. Your edits are still kept."));

// Capture before opening a reader or picker. A buffer restored to its original text
// can still differ from the applied document, even though changes(false) omits it.
function captureProject() {
  const source = currentSource();
  if (!source) throw new Error(m("Open a netlist first."));
  const snapshot = projectSnapshot();
  const sourceOwner = shell.commentOwner?.(entrySource(source)) ?? null;
  const edits = changes(false);
  const texts = new Map(Object.entries(edits));
  for (const path of unappliedPaths()) if (!texts.has(path)) texts.set(path, fileText(path));
  return {
    source, doc, snapshot, sourceOwner, edits, texts, level: levelName(), groups: pathGroups(),
    autoInclude: load("auto-include", true) === true, standard: includeStd(), formats: fileFormats(source),
  };
}

// Never combine an earlier draft with a later source selection or a replacement
// reader for the same name. Later typing alone does not change the captured text.
function stillCurrent(saved) {
  const now = projectSnapshot();
  return currentSource() === saved.source && doc === saved.doc && !isLibraryChanging() && !isLoading() &&
    saved.autoInclude === (load("auto-include", true) === true) && saved.standard === includeStd() &&
    JSON.stringify(fileFormats(saved.source)) === JSON.stringify(saved.formats) &&
    JSON.stringify(pathGroups()) === JSON.stringify(saved.groups) &&
    now.temporary === saved.snapshot.temporary && now.items.length === saved.snapshot.items.length &&
    now.items.every((item, i) => {
      const before = saved.snapshot.items[i];
      return item.path === before.path && item.source === before.source && item.read === before.read && item.owner === before.owner;
    });
}

async function draftContents() {
  const saved = captureProject();
  const f3Scope = activeFormat3Scope(saved);
  if (f3Scope) {
    if (saved.texts.size || (shell.reader && !saved.doc?.outline)) await readDraft(saved);
    return format3DraftContents(saved, f3Scope);
  }
  const original = { ...saved };
  if (saved.texts.size || (shell.reader && !saved.doc?.outline)) await readDraft(saved);
  const unit = unitOf(saved.source) ?? unitOf(saved.sourceOwner);
  if (unit && saved.doc?.outline) {
    saved.snapshot.unitReadings = await readBoundUnits(original, saved.doc.outline, unit);
  }
  await resolveCommentTargets(saved, shell.commentTargets);
  if (unit && !stillCurrent(original)) throw unverified();
  const contents = projectContents(saved);
  // One read per selected member, including retries. The picker and ZIP writer
  // consume the bytes we checked, never another read from disk or a live buffer.
  for (const e of contents.entries) {
    const read = e.read;
    let pending;
    e.read = () => pending ??= Promise.resolve().then(() => read()).then(bytesOf);
  }
  const outline = saved.doc?.outline;
  if (outline) {
    const names = new Map(contents.entries.map(e => [e.path, e.name]));
    if (unit) {
      const readings = new Map();
      for (const { id, document } of saved.snapshot.unitReadings) {
        readings.set(id, projectReading(document.outline, f => {
          const path = canonical(sourcePath(document, f));
          return names.get(path) ?? path;
        }));
      }
      contents.unit = bindingSnapshot(unit, names, readings);
    }
    contents.expected = projectReading(outline, (f, i) => {
      if (!i) return contents.entry;
      const path = canonical(sourcePath(outline, f));
      return names.get(path) ?? path;
    });
  }
  contents.standard = saved.standard;
  return contents;
}

// A background reading uses the shell's actual dialect, unit bindings, pool and
// Auto Include index. It never commits a drawing, applies edits or changes buffers.
async function readSnapshot(saved, source, edits, checkDraft = false) {
  if (!stillCurrent(saved)) throw unverified();
  let reader;
  try {
    reader = await shell.reader(source, edits, { background: true });
    const outline = await reader.outline();
    // A failed relative lookup may still resolve through the pool. The host
    // diagnostics, not the list of paths it tried, tell us which includes failed.
    if (!outline.files.length) throw unverified();
    if (checkDraft) {
      const errorKey = d => JSON.stringify([d.code, d.file, d.line, d.message]);
      const known = new Set((saved.doc?.outline?.diagnostics ?? []).filter(d => d.severity === "error").map(errorKey));
      if (outline.diagnostics.some(d => d.severity === "error" && !known.has(errorKey(d)))) throw unverified();
    }
    const document = { ...outline, outline, files: outline.files.map(f => ({ ...f })) };
    await reader.texts(document);
    for (const f of document.files) {
      if (await textHash(f.text) !== f.text_hash) throw unverified();
    }
    if (!stillCurrent(saved)) throw unverified();
    return document;
  } catch {
    throw unverified();
  } finally {
    reader?.finish(null, false);
  }
}

async function readDraft(saved) {
  const document = await readSnapshot(saved, entrySource(saved.source), Object.fromEntries(saved.texts), true);
  const view = saved.doc?.file;
  if (view && document.files.some(f => f.path === view)) document.file = view;
  else if (saved.source.view) saved.source = entrySource(saved.source);
  if (!document.levels.some(l => l.kind === "subckt" && l.title === saved.level)) saved.level = "(top)";
  saved.doc = document;
}

async function readBoundUnits(saved, outline, unit) {
  const { library } = unit;
  const visited = new Set(saved.snapshot.items.filter(item => unitOf(item.source)?.library === library).map(item => item.path));
  // Rebase drafts once against their original entry. Keep /<pool>/ until after
  // reading: a sibling with the same portable path must not inherit a pool edit.
  const absolute = new Map();
  for (const [path, text] of saved.texts) {
    const full = sourcePath(saved.doc, { path }).replace(/^<pool>\//, "/<pool>/");
    absolute.set(full, text);
  }
  return collectUnitReadings(unit, outline, visited, async id => {
    const source = unitSource(library, id);
    const document = await readSnapshot(saved, source, Object.fromEntries(absolute));
    const poolSourceFor = path => shell.poolSourceFor?.(document, path) ?? null;
    const edits = new Map(), paths = new Map();
    for (const file of document.files) {
      const full = sourcePath(document, file).replace(/^<pool>\//, "/<pool>/");
      const path = canonical(full);
      const other = paths.get(path);
      if (other && other !== full && (absolute.has(full) || absolute.has(other))) throw unverified();
      paths.set(path, full);
      if (absolute.has(full)) edits.set(path, absolute.get(full));
    }
    return { id, source, document, poolSourceFor, edits };
  });
}

/** Assemble the archive and its manifest from the same reading and captured readers. */
export function projectContents(saved = captureProject()) {
  const { source, doc, snapshot, sourceOwner, texts, edits, groups, level, autoInclude } = saved;
  const rawItems = snapshot.items.filter((item) => !item.builtin);
  const poolSourceFor = shell.poolSourceFor && ((path) => shell.poolSourceFor(doc, path));
  const prepared = prepareProjectFiles({ ...snapshot, items: rawItems, sourceOwner, poolSourceFor },
    source, doc, path => texts.get(path) ?? null, edits, shell.readFile);
  const items = prepared.items;
  const files = prepared.files
    .filter((file) => !file.path.startsWith("<bundled>"))
    .map((file) => (shell.encodeLike ? { ...file, read: inOwnEncoding(file) } : file));
  const external = source.external;
  if (external) {
    for (const [path, text] of Object.entries(external.files)) {
      if (!files.some((file) => file.path === path)) files.push({ path, read: () => text, required: false });
    }
  }
  const entry = entryPath(source, doc);
  const shown = shownPath(doc);
  const names = relativeNames(files.map((file) => file.path));
  const byPath = new Map(files.map((file, k) => [file.path, k]));
  const pool = [...(external ? source.pool : []), ...(prepared.pool ?? items.map(item => canonical(item.path)))]
    .filter((path, k, all) => byPath.has(path) && all.indexOf(path) === k);
  const paths = [];
  const pathKey = (path) => (shell.formatKey ? shell.formatKey(path) : path);
  const docFileKeys = new Set((doc?.files ?? []).map((f) => pathKey(canonical(sourcePath(doc, f)))));
  // a file's address, when it has one, says where it was from
  const entries = files.map((file, k) => ({
    name: names[k],
    path: file.path,
    read: file.read,
    url: addressOf(file.path, items, source) ?? undefined,
    required: Boolean(file.required || file.path === entry || (shown !== null && file.path === shown)),
    ...(file.requires?.length ? { _requires: file.requires } : {}),
  }));
  const searched = pool.map((path) => byPath.get(path));
  groups.forEach((group, n) => {
    const dir = `PATH/${n + 1}-${baseName(group.dir) || "path"}`;
    const prefix = group.dir.replace(/\\/g, "/").replace(/\/?$/, "/");
    paths.push({ dir, subfolders: group.subfolders });
    for (const path of group.files) {
      const rest = path.startsWith(prefix) ? path.slice(prefix.length) : baseName(path);
      searched.push(entries.length);
      entries.push({ name: `${dir}/${rest}`, path, read: () => shell.readFile(path), required: docFileKeys.has(pathKey(canonical(path))) });
    }
  });
  // each file has its name in the archive, portable, and its path in the project, which the manifest lists and the
  // netlists include: its own where it can (`gain%20.inc`), though the archive's escapes it (`gain%2520.inc`)
  const members = archiveNames([PROJECT_MANIFEST, ...entries.map((e) => e.name)]).slice(1);
  const final = projectPaths(entries.map((e) => e.name), members);
  entries.forEach((e, k) => { e.name = final[k]; e.member = members[k]; });
  // Map canonical dependency paths onto final project names (`requires?: string[]`) for pre-download review.
  const entryIndex = byPath.get(entry);
  if (entryIndex === undefined && entries[0]) entries[0].required = true;
  for (const e of entries) {
    if (!e._requires) continue;
    const deps = [];
    for (const p of e._requires) {
      if (p.startsWith("<bundled>")) continue;
      const k = byPath.get(p);
      if (k === undefined) throw new Error(`Missing project dependency ${p} for ${e.name}.`);
      const name = entries[k].name;
      if (name !== e.name && !deps.includes(name)) deps.push(name);
    }
    delete e._requires;
    if (deps.length) e.requires = deps;
  }
  const formats = {};
  for (const [index, e] of entries.entries()) {
    const name = snapshot.chosenFormat(e.path, e.url, files[index]?.source ?? source);
    if (name) formats[e.name] = name;
  }
  return {
    entries,
    entry: entries[entryIndex]?.name ?? entries[0]?.name,
    pool: searched.map((k) => entries[k].name),
    formats,
    level,
    file: shown === null ? null : entries[byPath.get(shown)]?.name ?? null,
    paths: paths.map(({ dir, subfolders }) => ({ path: dir, subfolders })),
    settings: { autoInclude },
    name: stem(entry),
  };
}

/** Read the final selection exactly as Open Project would, before asking where to save it. */
async function prepareArchive(contents, writeDisplay) {
  const files = [];
  let size = 0;
  const limit = shell.projectLimits?.projectBytes;
  for (const e of contents.entries) {
    try {
      const bytes = await e.read();
      size += bytes.length;
      if (limit && size > limit) throw new Error(m("The project is too large to save in this viewer."));
      files.push({ path: e.name, member: e.member, bytes, url: e.url });
    }
    catch (error) { throw new Error(`${e.path}: ${error.message || error}`); }
  }
  const manifest = await writeManifest({ archive: true, entry: contents.entry, files, pool: contents.pool, formats: contents.formats,
    level: contents.level, file: contents.file, paths: contents.paths, settings: contents.settings, display: writeDisplay ? currentDisplay() : {} });
  if (contents.expected) {
    const root = "/project/";
    const members = new Map(files.map(f => [f.member, f.bytes]));
    const read = await loadManifest(manifest, { root, limits: shell.projectLimits, readFile: name => members.get(name) });
    async function reading(source, autoInclude) {
      const outline = await shell.projectOutline(source, { autoInclude, includeStd: contents.standard });
      return projectReading(outline, f => {
        const path = canonical(sourcePath(outline, f));
        return path.startsWith(root) ? path.slice(root.length) : path;
      });
    }
    const after = await reading(read, read.settings.autoInclude);
    let pool;
    if (contents.unit && read.settings.autoInclude) {
      const { required } = projectSelection(contents);
      const extras = contents.pool.filter(name => !required.has(name));
      let requiredOnly;
      pool = {
        names: new Set(contents.pool), extras,
        read(count) {
          if (!count && requiredOnly) return requiredOnly;
          const omitted = new Set(extras.slice(count).map(name => root + name));
          const result = reading({ ...read, pool: read.pool.filter(path => !omitted.has(path)) }, true);
          if (!count) requiredOnly = result;
          return result;
        },
      };
    }
    const expected = contents.unit ? await expandBindings(contents.expected, after, contents.unit, pool) : contents.expected;
    verifyReading(expected, after);
  }
  return { name: contents.name, files, manifest };
}

function projectZip({ manifest, files }) {
  const json = `${JSON.stringify(manifest, null, 2)}\n`;
  // (the names are those of the manifest, made once by archiveNames: the archive writes them as they are)
  return libraryZip([{ path: PROJECT_MANIFEST, read: () => json }, ...files.map((f) => ({ path: f.member, read: () => f.bytes }))], { named: true });
}

/**
 * Ask, before a manifest of links is written, whether to write the display settings
 * shown into it: those settings, {} for none, or null when the user cancels.
 */
async function askDisplay(title, action) {
  const { row, box } = displayBox();
  const keep = await form({ title, text: "", parts: [row], action, answer: () => box.checked });
  if (keep === null) return null;
  return keep ? currentDisplay() : {};
}

/** File > Download Project (web) or Save Project (desktop). */
export async function saveProject() {
  if (!shell.saveProject || busy || modal() || isLibraryChanging()) return;
  const title = shell.platform === "web" ? m("Download Project") : m("Save Project");
  busy = true;
  let preparing = false;
  try {
    const draft = await draftContents();
    const extraRows = draft.format3 && draft.hasOverrides ? [overrideBox()] : [];
    const prepare = draft.format3 ? prepareFormat3Archive : prepareArchive;
    const contents = await reviewProject(draft, {
      title, action: shell.platform === "web" ? tr("Download") : tr("Save"), ...displayBox(), extraRows, prepare,
    });
    if (!contents) return;
    const saved = await shell.saveProject(`${contents.name}.zip`, async () => {
      preparing = true;
      note(m("Preparing project ZIP…"), 0);
      return projectZip(contents);
    });
    if (saved) note(shell.platform === "web" ? m`Downloaded project (${contents.files.length} files).` : m`Saved project ${saved}.`);
  } catch (error) {
    if (preparing) note("");
    await inform({ title, paragraphs: [m`Could not save the project: ${error.message || error}`] });
  } finally {
    busy = false;
  }
}

/**
 * File > Open Project: read a project's archive, put its files where the shell keeps them (the web's
 * page, a folder the desktop asks for), make them the Library's files, with the formats and settings
 * it gives, and open its entry at its level.
 */
export async function openProject() {
  if (!shell.pickProject || busy || modal() || isLibraryChanging() || isLoading()) return;
  busy = true;
  try {
    const picked = await shell.pickProject();
    if (!picked) return;
    const archive = readZip(picked.bytes);
    const listed = archive.get(PROJECT_MANIFEST);
    if (!listed) throw new Error(m`${picked.name} is not a project: it has no ${PROJECT_MANIFEST}.`);
    const limits = shell.projectLimits;
    if (limits?.projectBytes && listed.size > limits.projectBytes) throw new Error(m`${PROJECT_MANIFEST} is too large.`);
    let rawManifestText;
    let json;
    try {
      rawManifestText = new TextDecoder().decode(await listed.read());
      json = JSON.parse(rawManifestText);
    } catch { throw new Error(m`${PROJECT_MANIFEST} is not JSON.`); }
    if (json && typeof json === "object" && json.format === 3) {
      await openFormat3Project(picked, archive, rawManifestText, json, limits);
      return;
    }
    const size = Array.isArray(json.files) ? json.files.reduce((sum, file) => sum + (Number(file?.size) || 0), 0) : 0;
    if (limits?.projectBytes && size > limits.projectBytes) {
      const mb = (bytes) => Math.ceil(bytes / (1024 * 1024));
      throw new Error(m`The project holds ${mb(size)} MB, more than this page opens (${mb(limits.projectBytes)} MB). Open it in the desktop viewer.`);
    }
    const manifest = checkManifest(json, { archive: true, limits });
    for (const file of manifest.files) {
      const member = file.member ?? file.path;
      if (archive.get(member)?.size !== file.size) throw new Error(m`${member} is missing or has a different size in the archive.`);
    }
    if (!(await confirmLeave(m("open a project")))) return;
    const root = await shell.projectRoot(picked, json, archive);
    if (!root) return;
    const read = await loadManifest(json, { root, limits, readFile: async (path) => (archive.has(path) ? archive.get(path).read() : null) });
    const { source, items } = await shell.projectSource(read, picked);
    if (!(await setProjectFiles(items, read.formats, read.settings, source))) return;
    setSidebar(true);
    setPane("files");
    if (await openSource(source, false, undefined, false, null, null, true)) {
      // a level of a file the entry includes opens in the context of the entry, as it was shown
      await showLevel(read.level, read.file);
      const files = new Set(Object.keys(read.files).map((path) => path.replace(/\\/g, "/")));
      await offerDisplay(read.display, picked.name, read.displayIgnored, (path) => files.has(path.replace(/\\/g, "/")));
    }
  } catch (error) {
    await inform({ title: m("Open Project"), paragraphs: [m`Could not open the project: ${error.message || error}`] });
  } finally {
    busy = false;
  }
}

/**
 * The address of the Library's file at `path`, or null when it has none: a public package's, a file's
 * of a URL and those it includes (the source's `address`), or an external manifest's.
 */
function addressOf(path, items, source) {
  for (const item of items) {
    if (canonical(item.path) !== path) continue;
    if (item.url) return item.url;
    const address = item.source?.address?.(path);
    if (address) return address;
  }
  if (source?.external) return source.external.urls?.[path] ?? null;
  return source?.address?.(path) ?? null;
}

/**
 * File > Download Manifest (web): the manifest of the Library's files by their addresses alone, with
 * how they are set up, which Load Manifest or `?manifest=` opens as it is shown. Each file is fetched
 * again, for its SHA-256 and to see that it is still what the page holds. A file without an address,
 * or with changes, cannot be in it: Download Project keeps those.
 */
export async function downloadManifest() {
  if (!shell.saveManifest || busy || modal() || isLibraryChanging()) return;
  busy = true;
  const title = m("Download Manifest");
  try {
    const contents = projectContents();
    if (Object.keys(changes(false)).length) throw new Error(m("A manifest only links to URLs and cannot include unsaved edits. Use Download Project to save a ZIP archive with your changes."));
    const local = contents.entries.filter((e) => !e.url);
    if (local.length) {
      throw new Error(m`Local files have no web URL (${local.slice(0, 3).map((e) => e.name).join(", ")}${local.length > 3 ? "…" : ""}). Use Download Project to save them in a ZIP archive.`);
    }
    const display = await askDisplay(title, "Download");
    if (display === null) return;
    note(m("Fetching the library's files again…"), 0);
    const files = [];
    for (const e of contents.entries) {
      const url = e.url;
      const response = await fetch(url, { cache: "no-store" });
      if (!response.ok) throw new Error(m`${url} could not be fetched: ${response.status}.`);
      const bytes = new Uint8Array(await response.arrayBuffer());
      const held = await bytesOf(await e.read());
      if (archiveText(bytes) !== archiveText(held)) {
        throw new Error(m`${e.name} is not what ${url} holds now. Download Project keeps the file as it is shown.`);
      }
      files.push({ path: e.name, bytes, url });
    }
    const manifest = await writeManifest({ entry: contents.entry, files, pool: contents.pool, formats: contents.formats, level: contents.level,
      file: contents.file, settings: contents.settings, display, id: contents.name });
    await shell.saveManifest(`${contents.name}.json`, `${JSON.stringify(manifest, null, 2)}\n`);
    note(m`Downloaded the manifest of ${files.length} files.`);
  } catch (error) {
    note("");
    await inform({ title, paragraphs: [m`Could not download the manifest: ${error.message || error}`] });
  } finally {
    busy = false;
  }
}

/** Decode as the core does, without changing the archived bytes. */
function archiveText(bytes) {
  try { return new TextDecoder("utf-8", { fatal: true }).decode(bytes); }
  catch {
    let text = "";
    for (let i = 0; i < bytes.length; i += 8192) text += String.fromCharCode(...bytes.subarray(i, i + 8192));
    return text;
  }
}

/** File > Open > Load Manifest (web): a manifest file the user chooses; Format 3 routes through the Rust manifest engine. */
export async function openManifest() {
  if (!shell.pickManifest || busy || modal() || isLibraryChanging() || isLoading()) return;
  busy = true;
  try {
    const picked = await shell.pickManifest();
    if (!picked) return;
    let json;
    try { json = JSON.parse(picked.text); }
    catch { throw new Error(m`${picked.name} is not JSON.`); }
    if (json && typeof json === "object" && json.format === 3) {
      const { openBrowserFormat3Manifest } = await import("./library-open.js");
      await openBrowserFormat3Manifest({ name: picked.name, text: picked.text, size: picked.size ?? null, json });
      return;
    }
    checkManifest(json);
    const source = shell.sourceFromManifestJson(json, picked.name);
    if (await openSource(source, false)) {
      await showManifestLevel(source);
      const external = source.external;
      await offerDisplay(external?.display, picked.name, external?.displayIgnored,
        (path) => !!external && (path in external.files || external.pool.includes(path)));
    }
  } catch (error) {
    await inform({ title: m("Load Manifest"), paragraphs: [m`Could not load the manifest: ${error.message || error}`] });
  } finally {
    busy = false;
  }
}
