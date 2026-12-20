// Unified Format 3 manifest engine bridge: delegates all parsing, validation, and merging
// strictly to the single-authority Rust rnl-manifest engine (Desktop native IPC or Web/Local WASM),
// loads manifest files lazily through the unified ResultCache with TrustOrigin enforcement, and
// drives mount lifecycle, config 3-part handling, and live rebuilds on overrides/edits.

import { m } from "./i18n.js";
import { choose, inform } from "./dialog.js";
import { displayFollows, offerDisplay } from "./display.js";
import { changes } from "./edits.js";
import { getOrFetchCachedContent, invalidateCachedContent } from "./file-reading.js";
import { showLevel, showManifestBar } from "./manifest-bar.js";
import { networkFetch } from "./network.js";
import { currentSource, openSource } from "./open.js";
import { shell } from "./shell.js";
import { bindings, doc } from "./state.js";
import { entrySource } from "./visit-source.js";
import {
  SESSION_MOUNT_ID,
  allowsLocalDisk,
  isRemoteTrust,
  localizedText,
  logicalPathFromWorkspace,
  mountDisplayName,
  mountStore,
  normalizeLogicalPath,
  physicalKeyOf,
  workspacePathOf,
} from "./library-mounts.js";

/** Decode UTF-8 bytes with Latin-1 fallback matching `rnl-runtime`. */
function decodeBytes(bytes) {
  const u8 = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(u8);
  } catch {
    let out = "";
    for (let i = 0; i < u8.length; i += 8192) {
      out += String.fromCharCode(...u8.subarray(i, i + 8192));
    }
    return out;
  }
}

/** Lowercase 64-hex SHA-256 of bytes. */
async function sha256Hex(bytes) {
  const u8 = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  const digest = await crypto.subtle.digest("SHA-256", u8);
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

/** Verify optional `size` and `sha256` integrity declarations on fetched/read bytes. */
export async function verifyIntegrity(bytes, expectedSha256, expectedSize, label = "file") {
  const u8 = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  if (typeof expectedSize === "number" && u8.byteLength !== expectedSize) {
    throw new Error(`${label} size mismatch: expected ${expectedSize} bytes, got ${u8.byteLength}.`);
  }
  if (typeof expectedSha256 === "string" && expectedSha256) {
    const actual = await sha256Hex(u8);
    if (actual !== expectedSha256.toLowerCase()) {
      throw new Error(`${label} SHA-256 integrity mismatch.`);
    }
  }
}

/** Single-authority Rust manifest parser/validator (Desktop IPC or Web/Local WASM). */
export async function parseManifestViaRust({ input, origin = "local", base, archiveId } = {}) {
  if (typeof shell.parseManifest !== "function") {
    throw new Error("The active shell does not expose the Rust manifest engine.");
  }
  const text = typeof input === "string" ? input : JSON.stringify(input);
  return shell.parseManifest({
    input: text,
    origin,
    ...(base !== undefined ? { base } : {}),
    ...(archiveId !== undefined ? { archiveId } : {}),
  });
}

/** Single-authority Rust manifest merger (Desktop IPC or Web/Local WASM). */
export async function mergeManifestsViaRust({ layers = [], mountId = SESSION_MOUNT_ID } = {}) {
  if (typeof shell.mergeManifests !== "function") {
    throw new Error("The active shell does not expose the Rust manifest engine.");
  }
  return shell.mergeManifests({
    layers: layers.map((l) => ({
      input: typeof l.input === "string" ? l.input : JSON.stringify(l.input),
      origin: l.origin ?? "local",
      ...(l.base !== undefined ? { base: l.base } : {}),
      ...(l.archiveId !== undefined ? { archiveId: l.archiveId } : {}),
    })),
    mountId,
  });
}

/**
 * Read one logical file of `mount` through the unified evictable ResultCache while
 * strictly enforcing `entry.trust` and optional `sha256`/`size` integrity checks.
 */
export async function readMountFileText(mount, logicalPath, { reload = false, foreground = true } = {}) {
  const norm = normalizeLogicalPath(logicalPath);
  const entry = mount.manifest?.files?.[norm];

  // Unlisted relative fallback within the mount's base directory or remote URL.
  if (!entry) {
    const trust = mount.manifest?.trust ?? "local-user";
    if (mount.readers?.has(norm)) {
      const read = mount.readers.get(norm);
      const raw = await read(reload);
      if (typeof raw === "string") return raw;
      if (raw instanceof Blob) return decodeBytes(new Uint8Array(await raw.arrayBuffer()));
      if (raw instanceof Uint8Array || raw instanceof ArrayBuffer) return decodeBytes(raw);
    }
    if (isRemoteTrust(trust) && mount.base) {
      const url = new URL(norm, mount.base.endsWith("/") ? mount.base : `${mount.base}/`).href;
      try {
        const res = await getOrFetchCachedContent({
          physicalKey: `remote:${url}`,
          trustOrigin: "remote",
          forceReload: reload,
          fetchRaw: async () => {
            const got = await networkFetch({ url, purpose: "file", foreground });
            return { bytes: got.bytes };
          },
        });
        return decodeBytes(res.bytes);
      } catch (e) {
        if (e?.kind === "not-found" || e?.status === 404) return null;
        throw e;
      }
    }
    if (allowsLocalDisk(trust) && mount.sourceFor && mount.base) {
      const diskPath = `${mount.base.replace(/\/+$/, "")}/${norm}`;
      const src = mount.sourceFor(diskPath);
      if (src?.read) return src.read(diskPath, reload);
      if (src?.open) {
        try { return (await src.open(reload))?.text ?? null; }
        catch { return null; }
      }
    }
    return null;
  }

  const trust = entry.trust ?? mount.manifest?.trust ?? "local-user";
  const physKey = physicalKeyOf(entry, `${mount.mountId}:${norm}`);
  if (reload) invalidateCachedContent(physKey);

  // 1. Inline text entry.
  if (entry.source?.kind === "text" && typeof entry.source.text === "string") {
    const bytes = new TextEncoder().encode(entry.source.text);
    await verifyIntegrity(bytes, entry.sha256, entry.size, norm);
    return entry.source.text;
  }

  // 2. Remote HTTPS source (never touches local disk).
  if (entry.anchored_source?.kind === "remote" && entry.anchored_source.url) {
    const url = entry.anchored_source.url;
    const res = await getOrFetchCachedContent({
      physicalKey: physKey,
      trustOrigin: trust,
      forceReload: reload,
      fetchRaw: async () => {
        const got = mount.fetchRemote
          ? await mount.fetchRemote(url)
          : await networkFetch({
              url,
              purpose: "file",
              foreground,
              ...(entry.sha256 ? { integrity: `sha256:${entry.sha256}` } : {}),
            });
        const bytes = got?.bytes instanceof Uint8Array ? got.bytes : new TextEncoder().encode(String(got ?? ""));
        await verifyIntegrity(bytes, entry.sha256, entry.size, norm);
        return { bytes };
      },
    });
    return decodeBytes(res.bytes);
  }

  // 3. Explicit reader handle (e.g. Web folder / FileList / in-memory map).
  if (mount.readers?.has(norm)) {
    const read = mount.readers.get(norm);
    const res = await getOrFetchCachedContent({
      physicalKey: physKey,
      trustOrigin: trust,
      forceReload: reload,
      fetchRaw: async () => {
        const raw = await read(reload);
        let bytes;
        if (typeof raw === "string") bytes = new TextEncoder().encode(raw);
        else if (raw instanceof Blob) bytes = new Uint8Array(await raw.arrayBuffer());
        else if (raw instanceof Uint8Array) bytes = raw;
        else if (raw instanceof ArrayBuffer) bytes = new Uint8Array(raw);
        else throw new Error(`Could not read ${norm}.`);
        await verifyIntegrity(bytes, entry.sha256, entry.size, norm);
        return { bytes };
      },
    });
    return decodeBytes(res.bytes);
  }

  // 4. Local disk file (strictly guarded by `allowsLocalDisk(trust)`).
  if (entry.anchored_source?.kind === "local" && entry.anchored_source.path) {
    if (!allowsLocalDisk(trust)) {
      throw new Error(`Security policy blocked local disk read for ${norm} (trust: ${trust}).`);
    }
    const diskPath = entry.anchored_source.path;
    const res = await getOrFetchCachedContent({
      physicalKey: physKey,
      trustOrigin: trust,
      forceReload: reload,
      fetchRaw: async () => {
        let bytes = null;
        if (mount.sourceFor) {
          const src = mount.sourceFor(diskPath);
          if (src?.poolBytes) {
            const raw = await src.poolBytes(diskPath);
            if (raw) bytes = new Uint8Array(raw);
          } else if (src?.open) {
            const opened = await src.open(reload);
            if (opened?.text !== undefined) bytes = new TextEncoder().encode(opened.text);
          }
        }
        if (!bytes && shell.readFile) {
          bytes = new Uint8Array(await shell.readFile(diskPath));
        }
        if (!bytes) throw new Error(`Could not read ${diskPath}.`);
        await verifyIntegrity(bytes, entry.sha256, entry.size, norm);
        return { bytes };
      },
    });
    return decodeBytes(res.bytes);
  }

  return null;
}

/**
 * Create a live Viewer source bound to `(mountId, logicalPath)` with a freshly compiled
 * Format 3 `BuildContext`, preloaded entry & binding targets, and on-demand file reader.
 */
export async function createMountSource(mountId, logicalPath, { reload = false, globalPaths = [] } = {}) {
  const mount = mountStore.getMount(mountId);
  if (!mount) throw new Error(`Mount ${mountId} is not available.`);
  const norm = normalizeLogicalPath(logicalPath);
  const entryMeta = mount.manifest?.files?.[norm];
  const trust = entryMeta?.trust ?? mount.manifest?.trust ?? "local-user";
  const remote = isRemoteTrust(trust);
  const wsPath = workspacePathOf(mount, norm);

  // Compile rules first so we know which binding targets / symbols / pool files to preload.
  const compiled = await mountStore.compileBuildContext(mountId, norm, {
    globalPaths,
    autoIncludeDefault: undefined,
    includeStdDefault: undefined,
  });

  // Preload entry + binding targets + binding symbols + explicit include targets so the core
  // has all referenced interfaces without forcing an eager read of unrelated library files.
  const preloadSet = new Set([norm]);
  for (const b of compiled.buildContext.bindings || []) {
    const bEntry = logicalPathFromWorkspace(mount, b.entry);
    if (bEntry) preloadSet.add(bEntry);
    if (b.symbol) {
      const bSym = logicalPathFromWorkspace(mount, b.symbol);
      if (bSym) preloadSet.add(bSym);
    }
    for (const c of b.candidates || []) {
      const cEntry = logicalPathFromWorkspace(mount, c.entry);
      if (cEntry) preloadSet.add(cEntry);
      if (c.symbol) {
        const cSym = logicalPathFromWorkspace(mount, c.symbol);
        if (cSym) preloadSet.add(cSym);
      }
    }
  }
  for (const poolWs of compiled.buildContext.pool || []) {
    const lp = logicalPathFromWorkspace(mount, poolWs);
    if (lp) preloadSet.add(lp);
  }

  const loadedTexts = {};
  for (const lp of preloadSet) {
    try {
      const text = await readMountFileText(mount, lp, { reload });
      if (typeof text === "string") loadedTexts[workspacePathOf(mount, lp)] = text;
    } catch (error) {
      if (lp === norm) throw error;
    }
  }
  if (loadedTexts[wsPath] === undefined) {
    throw new Error(`Could not read ${norm}.`);
  }

  // Merge loaded texts into compiled buildContext (desktop remote builds also use context.files).
  const buildContext = {
    ...compiled.buildContext,
    files: { ...compiled.buildContext.files, ...loadedTexts },
  };
  const readonly = remote || !allowsLocalDisk(trust) || entryMeta?.source?.kind === "text" || Boolean(entryMeta?.sha256);

  const read = async (reqPath, again = false) => {
    const clean = String(reqPath || "").replaceAll("\\", "/").replace(/^\/?<pool>(?=\/)/, "");
    if (Object.hasOwn(buildContext.files, clean) && !again) return buildContext.files[clean];
    const lp = logicalPathFromWorkspace(mount, clean);
    if (lp !== null) {
      const text = await readMountFileText(mount, lp, { reload: again });
      if (typeof text === "string") {
        buildContext.files[clean] = text;
        return text;
      }
    }
    return null;
  };

  const source = {
    mountId,
    logicalPath: norm,
    path: wsPath,
    name: entryMeta?.label || norm,
    trust,
    ...(remote ? { remote: true } : {}),
    ...(readonly ? { readonly: true } : {}),
    buildContext,
    manifestFormats: compiled.formats,
    rulesVersion: compiled.rulesVersion,
    // Keep desktop non-remote local files mapped cleanly when opening via local disk.
    ...(shell.platform === "desktop" && !remote ? { text: loadedTexts[wsPath] } : {}),
    async open(again = false) {
      const text = await read(wsPath, again);
      if (text === null) throw new Error(`Could not read ${norm}.`);
      return { path: wsPath, text };
    },
    read,
  };
  return source;
}

/**
 * Apply the 3-part `config` lifecycle of a mounted Format 3 library after its entry opens:
 *   1. `config.file` / `config.level`: navigate immediately with NO confirmation prompt.
 *   2. `config.auto_include` / `config.include_std`: already scoped inside `buildContext`.
 *   3. `config.display`: prompt ONCE on first entry; restored on leave, re-applied on re-enter.
 */
export async function applyMountConfig(mount, { navigateLocation = true, promptDisplay = true } = {}) {
  if (!mount || mount.mountId === SESSION_MOUNT_ID) return;
  const cfg = mount.manifest?.config || {};

  // Show slim manifest bar when metadata (name/author/source) is present.
  const meta = mount.manifest?.meta || {};
  const hasBar = Boolean(mount.manifest?.name || meta.author || meta.source);
  if (hasBar) {
    showManifestBar({
      title: typeof mount.manifest.name === "string" ? { en: mount.manifest.name } : mount.manifest.name,
      author: meta.author,
      source: meta.source,
    });
  }

  // Part 1: initial file / level (no prompt).
  if (navigateLocation && cfg.level) {
    const fileWs = cfg.file ? workspacePathOf(mount, cfg.file) : null;
    await showLevel(cfg.level, fileWs);
  }

  // Part 3: one-time prompt for `config.display`, scoped to files of this mount.
  const display = cfg.display || {};
  const belongsToMount = (wsPath) => logicalPathFromWorkspace(mount, wsPath) !== null;
  if (promptDisplay && Object.keys(display).length > 0 && !mount.configState.displayPrompted) {
    mount.configState.displayPrompted = true;
    await offerDisplay(display, `mount:${mount.mountId}`, cfg.display_ignored || [], belongsToMount);
  } else {
    displayFollows(mount.activeEntry ? workspacePathOf(mount, mount.activeEntry) : null);
  }
}

/** Open a specific logical file in `(mountId, logicalPath)`. */
export async function openMountEntry(mountId, logicalPath, {
  keep = false,
  edited = undefined,
  fresh = false,
  navigation = null,
  confirmed = false,
  navigateLocation = false,
  promptDisplay = true,
  options = {},
} = {}) {
  const mount = mountStore.getMount(mountId);
  if (!mount) return false;
  const norm = normalizeLogicalPath(logicalPath);
  const source = await createMountSource(mountId, norm, { reload: fresh });
  const ok = await openSource(source, keep, edited, fresh, navigation, null, confirmed, options);
  if (ok) {
    mount.activeEntry = norm;
    await applyMountConfig(mount, { navigateLocation, promptDisplay });
  }
  return ok;
}

/** Choose an entry when a mounted Format 3 library exposes multiple `entries`. */
export async function chooseMountEntry(mount, forcePrompt = false) {
  const entries = mount.manifest?.entries?.length
    ? mount.manifest.entries
    : Object.keys(mount.manifest?.files || {});
  if (!entries.length) return null;
  if (!forcePrompt && entries.length === 1) return entries[0];
  const title = mountDisplayName(mount);
  const picked = await choose({
    title: m("Choose Entry"),
    text: `${title} offers ${entries.length} entries to open.`,
    items: entries.map((lp) => {
      const label = mount.manifest.files?.[lp]?.label;
      return { label: label ? `${label} (${lp})` : lp, value: lp };
    }),
    filter: entries.length > 8,
  });
  return picked ?? null;
}

/**
 * Parse a Format 3 (or adapted F1/F2) manifest via the Rust engine and mount it strictly
 * according to `manifest.kind` (`"library"` -> L2 isolated; `"session"` -> L1 session merge),
 * with NO mode-choice popup.
 */
export async function mountAndOpenManifest({
  text,
  origin = "local",
  base = "",
  archiveId,
  name = "manifest.json",
  readers = null,
  sourceFor = null,
  fetchRemote = null,
  open = true,
} = {}) {
  const manifest = await parseManifestViaRust({ input: text, origin, base, archiveId });
  const kind = manifest.kind || "session";
  let mount;
  if (kind === "library") {
    mount = mountStore.mountLibrary({
      manifest,
      rawJson: typeof text === "string" ? text : `${JSON.stringify(text, null, 2)}\n`,
      origin,
      base,
      name,
      readers,
      sourceFor,
      fetchRemote,
    });
  } else {
    mount = mountStore.mergeIntoSession({
      manifest,
      readers,
      sourceFor,
      fetchRemote,
    });
  }
  if (!open) return { mount, manifest, opened: false };

  const entryPath = kind === "library"
    ? await chooseMountEntry(mount, false)
    : (manifest.entries?.[0] ?? Object.keys(manifest.files || {})[0] ?? null);
  if (!entryPath) return { mount, manifest, opened: false };

  const opened = await openMountEntry(mount.mountId, entryPath, {
    navigateLocation: true,
    promptDisplay: kind === "library",
  });

  // For `kind: "session"`, offer `config.display` once immediately, then never persist it.
  if (opened && kind === "session") {
    const cfg = manifest.config || {};
    if (cfg.level) {
      await showLevel(cfg.level, cfg.file ? workspacePathOf(mount, cfg.file) : null);
    }
    if (cfg.display && Object.keys(cfg.display).length > 0) {
      const sessionPaths = new Set(Object.keys(manifest.files || {}).map((lp) => workspacePathOf(mount, lp)));
      await offerDisplay(cfg.display, `session-manifest:${name}:${Date.now()}`, cfg.display_ignored || [], (p) => sessionPaths.has(p));
    }
  }
  return { mount, manifest, opened, entryPath };
}

/**
 * Rebuild the currently displayed mount document after session overrides, manifest JSON edits,
 * or PATH priority changes, preserving the current level, view, and pending edits.
 */
export async function rebuildActiveMount({ keepDirty = true, navigation = null } = {}) {
  const src = entrySource(currentSource());
  if (!src?.mountId || !src?.logicalPath) return false;
  const mount = mountStore.getMount(src.mountId);
  if (!mount) return false;
  const bound = doc ? bindings.get(doc) : null;
  const bind = bound ? { subckt: bound.subckt, params: bound.given } : undefined;
  const nextSource = await createMountSource(src.mountId, src.logicalPath);
  return openSource(nextSource, true, changes(true), false, navigation, null, true, {
    oneLine: true,
    keepDirty,
    ...(bind ? { bind, bound } : {}),
  });
}

/**
 * Resolve a bound subcircuit target (`bound = { entry, definition, symbol?, label? }`)
 * for a Format 3 mounted source so `subcircuits.js` can descend into it cleanly.
 */
export async function mountBoundSource(source, bound) {
  const entry = entrySource(source);
  if (!entry?.mountId || !bound?.entry) return null;
  const mount = mountStore.getMount(entry.mountId);
  if (!mount) return null;
  const targetLp = logicalPathFromWorkspace(mount, bound.entry) ?? normalizeLogicalPath(bound.entry);
  if (!targetLp || !Object.hasOwn(mount.manifest?.files || {}, targetLp)) return null;
  return createMountSource(entry.mountId, targetLp);
}

/** Synchronous check whether a Format 3 mounted source can resolve `bound.entry`. */
export function hasMountBoundTarget(source, bound) {
  const entry = entrySource(source);
  if (!entry?.mountId || !bound?.entry) return false;
  const mount = mountStore.getMount(entry.mountId);
  if (!mount) return false;
  const targetLp = logicalPathFromWorkspace(mount, bound.entry) ?? normalizeLogicalPath(bound.entry);
  return Boolean(targetLp && Object.hasOwn(mount.manifest?.files || {}, targetLp));
}

/** Helper to report a manifest engine error cleanly to the user. */
export function reportManifestError(title, error) {
  const msg = error instanceof Error ? error.message : String(error);
  return inform({ title, paragraphs: [msg] });
}
