// Unified Format 3 manifest engine bridge: delegates all parsing, validation, and merging
// strictly to the single-authority Rust rnl-manifest engine (Desktop native IPC or Web/Local WASM),
// loads manifest files lazily through the unified ResultCache with TrustOrigin & integrity enforcement,
// and drives mount lifecycle, config 3-part handling, and live rebuilds on overrides/edits/PATH changes.

import { locale, m } from "./i18n.js";
import { isCommentFile } from "./comment-names.js";
import { choose, inform } from "./dialog.js";
import { displayFollows, offerDisplay } from "./display.js";
import { confirmLeave } from "./editor.js";
import { changes, dirtyByPhysicalKey, dirtyPaths, physicalKeyOfBuffer, unappliedPaths } from "./edits.js";
import { getOrFetchCachedContent, invalidateCachedContent } from "./file-reading.js";
import { effectiveRulesVersion } from "./file-results.js";
import { showLevel, showManifestBar } from "./manifest-bar.js";
import { navigate } from "./navigation.js";
import { NetworkFetchError, formatNetworkFailureParagraphs, isNetworkAllowed, networkFetch } from "./network.js";
import { currentSource, openSource } from "./open.js";
import { shell } from "./shell.js";
import { sourcePath } from "./source-path.js";
import { includeStd } from "./standard-package.js";
import { bindings, doc } from "./state.js";
import { showFile } from "./text.js";
import { parseIncludeDirective } from "./text-lines.js";
import { load } from "./util.js";
import { entrySource } from "./visit-source.js";
import {
  SESSION_MOUNT_ID,
  allowsLocalDisk,
  isRemoteTrust,
  isTrustCompatible,
  logicalDirname,
  logicalPathFromWorkspace,
  mountDisplayName,
  mountStore,
  normalizeIncludeKey,
  normalizeLogicalPath,
  normalizePhysicalPath,
  pathBasename,
  physicalKeyOf,
  workspacePathOf,
} from "./library-mounts.js";

/** Map a manifest input `origin` string to its canonical `TrustOrigin`. */
export function trustFromOrigin(origin) {
  switch (origin) {
    case "local": return "local-user";
    case "agent": return "local-agent";
    case "remote": return "remote";
    case "archive": return "offline-archive";
    case "embed": return "embed-inline";
    case "panel": return "panel-snapshot";
    default: return "local-user";
  }
}

/** Join a local filesystem directory and a relative path, normalizing `.` and `..` segments cleanly. */
function joinLocalPath(baseDir, relPath) {
  const base = String(baseDir || "").replaceAll("\\", "/").replace(/\/+$/, "");
  const rel = String(relPath || "").replaceAll("\\", "/").replace(/^\.\//, "");
  if (!base) return rel;
  if (!rel) return base;
  if (/^(?:\/|[A-Za-z]:\/)/.test(rel)) return rel;
  const lead = base.startsWith("//") ? "//" : base.startsWith("/") ? "/" : "";
  const parts = `${base.slice(lead.length)}/${rel}`.split("/");
  const out = [];
  for (const seg of parts) {
    if (!seg || seg === ".") continue;
    if (seg === ".." && out.length && out.at(-1) !== ".." && !(out.length === 1 && /^[A-Za-z]:$/.test(out[0]))) {
      out.pop();
    } else {
      out.push(seg);
    }
  }
  return lead + out.join("/");
}

/** Parent directory of a local filesystem path (`""` if none). */
function localDirname(rawPath) {
  const s = String(rawPath || "").replaceAll("\\", "/").replace(/\/+$/, "");
  const slash = s.lastIndexOf("/");
  if (slash < 0) return "";
  if (slash === 0) return "/";
  return s.slice(0, slash);
}

/** Whether `rawPath` is a local absolute filesystem path (Unix or Windows drive). */
const isAbsoluteLocalPath = (rawPath) => typeof rawPath === "string" && (/^\//.test(rawPath) || /^[A-Za-z]:\//.test(rawPath));

/** Read raw bytes from a `sourceFor(diskPath)` handle (preserving BOM/Latin-1 bytes before decoding). */
async function readRawBytesFromSource(src, diskPath, reload) {
  if (!src) return null;
  if (typeof src.poolBytes === "function") {
    const raw = await src.poolBytes(diskPath);
    if (raw) return raw instanceof Uint8Array ? raw : new Uint8Array(raw);
  }
  if (src.files?.get?.(diskPath)) {
    const blob = await src.files.get(diskPath)();
    if (blob) return new Uint8Array(await blob.arrayBuffer());
  }
  if (typeof src.read === "function") {
    const text = await src.read(diskPath, reload);
    if (typeof text === "string") return new TextEncoder().encode(text);
  }
  if (typeof src.open === "function") {
    const opened = await src.open(reload);
    if (opened?.text !== undefined) return new TextEncoder().encode(opened.text);
  }
  return null;
}

/** Registered providers from `pool.js` for ordered global PATH groups and loose L1 Session items. */
let globalPathsProvider = null;
let looseSessionProvider = null;

/** Register live Session/PATH context providers from `pool.js` without circular startup hazards. */
export function setSessionContextProviders({ getGlobalPaths = null, getLooseSessionItems = null } = {}) {
  if (typeof getGlobalPaths === "function") globalPathsProvider = getGlobalPaths;
  if (typeof getLooseSessionItems === "function") looseSessionProvider = getLooseSessionItems;
}

/** Read current ordered global PATH directories (from live `pool.js` or persisted settings). */
export function currentGlobalPaths() {
  if (globalPathsProvider) return globalPathsProvider();
  if (!shell.pathPackages) return [];
  const raw = load("search-paths", []);
  const deepRaw = load("search-paths-subfolders", []);
  const deep = new Set(Array.isArray(deepRaw) ? deepRaw.filter((p) => typeof p === "string") : []);
  return Array.isArray(raw)
    ? raw.filter((p) => typeof p === "string").map((dir) => ({ dir, subfolders: deep.has(dir), files: [] }))
    : [];
}

/** Read current loose L1 Session items (non-builtin files in `pool.js`). */
export function currentLooseSessionItems() {
  return looseSessionProvider ? looseSessionProvider() : [];
}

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

/** Build structured `{ sha256?, size? }` integrity constraint object for `ResultCache` & `networkFetch`. */
export function buildIntegrityConstraint(entry) {
  if (!entry || typeof entry !== "object") return null;
  const hasSha = typeof entry.sha256 === "string" && entry.sha256.length > 0;
  const hasSize = typeof entry.size === "number";
  if (!hasSha && !hasSize) return null;
  return {
    ...(hasSha ? { sha256: entry.sha256.toLowerCase() } : {}),
    ...(hasSize ? { size: entry.size } : {}),
  };
}

/** Verify optional `size` and `sha256` integrity declarations on fetched/read bytes. */
export async function verifyIntegrity(bytes, expectedSha256, expectedSize, label = "file") {
  const u8 = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  if (typeof expectedSize === "number" && u8.byteLength !== expectedSize) {
    const err = new Error(`${label} size mismatch: expected ${expectedSize} bytes, got ${u8.byteLength}.`);
    err.kind = "integrity-mismatch";
    throw err;
  }
  if (typeof expectedSha256 === "string" && expectedSha256) {
    const actual = await sha256Hex(u8);
    if (actual !== expectedSha256.toLowerCase()) {
      const err = new Error(`${label} SHA-256 integrity mismatch.`);
      err.kind = "integrity-mismatch";
      throw err;
    }
  }
}

/** Read raw bytes from a loose `pool.js` item (`item.read` or `item.source`). */
async function readLooseItemText(item, reload = false) {
  if (!item) return null;
  if (typeof item.read === "function") {
    const raw = await item.read(reload);
    if (typeof raw === "string") return raw;
    if (raw instanceof Blob) return decodeBytes(new Uint8Array(await raw.arrayBuffer()));
    if (raw instanceof Uint8Array || raw instanceof ArrayBuffer) return decodeBytes(raw);
  }
  if (item.source?.text !== undefined) return item.source.text;
  if (item.source?.open) {
    const opened = await item.source.open(reload);
    return typeof opened?.text === "string" ? opened.text : null;
  }
  if (item.path && shell.readFile) {
    return decodeBytes(new Uint8Array(await shell.readFile(item.path)));
  }
  return null;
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

/** Create a structured cross-trust security error. */
function trustError(message) {
  const err = new Error(message);
  err.kind = "trust-denied";
  return err;
}

/**
 * Read one logical file of `mount` through the unified evictable ResultCache while
 * strictly enforcing BOTH `callerTrust` and `entry.trust` isolation and raw-byte
 * `{ sha256, size }` integrity verification.
 */
export async function readMountFileText(mount, logicalPath, {
  reload = false,
  foreground = true,
  callerTrust = null,
  callerBase = null,
  physicalPath = null,
} = {}) {
  const norm = normalizeLogicalPath(logicalPath);
  const entry = mount.manifest?.files?.[norm];

  // Unlisted relative fallback within the mount's base directory or remote URL.
  if (!entry) {
    const effectiveCallerTrust = callerTrust ?? mount.manifest?.trust ?? "local-user";
    if (!allowsLocalDisk(effectiveCallerTrust)) {
      if (isRemoteTrust(effectiveCallerTrust)) {
        const remoteBase = (callerBase && /^https?:\/\//i.test(callerBase))
          ? callerBase
          : (mount.base && /^https?:\/\//i.test(mount.base) ? mount.base : null);
        if (!remoteBase) return null;
        const url = new URL(norm, remoteBase.endsWith("/") ? remoteBase : `${remoteBase}/`).href;
        try {
          const res = await getOrFetchCachedContent({
            physicalKey: `remote:${url}`,
            integrity: null,
            trustOrigin: "remote",
            forceReload: reload,
            fetchRaw: async () => {
              const got = mount.fetchRemote
                ? await mount.fetchRemote(url)
                : await networkFetch({ url, purpose: "file", foreground });
              const bytes = got?.bytes instanceof Uint8Array ? got.bytes : new TextEncoder().encode(String(got ?? ""));
              return { bytes };
            },
          });
          return decodeBytes(res.bytes);
        } catch (e) {
          if (e?.kind === "not-found" || e?.status === 404) return null;
          throw e;
        }
      }
      // Restricted non-remote trust never falls back to local disk or local readers.
      return null;
    }

    // Local-disk-capable caller: only allow local mount readers/disk when the mount itself allows local disk.
    if (!allowsLocalDisk(mount.manifest?.trust ?? "local-user")) return null;
    if (mount.readers?.has(norm)) {
      const read = mount.readers.get(norm);
      const raw = await read(reload);
      if (typeof raw === "string") return raw;
      if (raw instanceof Blob) return decodeBytes(new Uint8Array(await raw.arrayBuffer()));
      if (raw instanceof Uint8Array || raw instanceof ArrayBuffer) return decodeBytes(raw);
    }
    const baseDir = callerBase && !/^https?:\/\//i.test(callerBase) ? callerBase : mount.base;
    const diskPath = physicalPath
      || (baseDir && !/^https?:\/\//i.test(baseDir) ? joinLocalPath(baseDir, norm) : null);
    if (diskPath) {
      const unlistedKey = `local:${normalizePhysicalPath(diskPath)}`;
      if (reload) invalidateCachedContent(unlistedKey);
      try {
        const res = await getOrFetchCachedContent({
          physicalKey: unlistedKey,
          integrity: null,
          trustOrigin: effectiveCallerTrust,
          forceReload: reload,
          fetchRaw: async () => {
            let bytes = null;
            if (mount.sourceFor) {
              try {
                bytes = await readRawBytesFromSource(mount.sourceFor(diskPath), diskPath, reload);
              } catch {
                bytes = null;
              }
            }
            if (!bytes && typeof shell.readFile === "function") {
              bytes = new Uint8Array(await shell.readFile(diskPath));
            }
            if (!bytes) {
              const err = new Error(`Could not read ${diskPath}.`);
              err.kind = "not-found";
              throw err;
            }
            return { bytes };
          },
        });
        return decodeBytes(res.bytes);
      } catch {
        return null;
      }
    }
    return null;
  }

  const trust = entry.trust ?? mount.manifest?.trust ?? "local-user";
  if (callerTrust !== null) {
    if (!isTrustCompatible(callerTrust, trust)) {
      throw trustError(`Security policy blocked cross-trust read of "${norm}" (${trust}) from ${callerTrust}.`);
    }
    if (!allowsLocalDisk(callerTrust) && entry.anchored_source?.kind === "local") {
      throw trustError(`Security policy blocked local disk read of "${norm}" from ${callerTrust}.`);
    }
  }

  const integrity = buildIntegrityConstraint(entry);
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
    const fetchRemote = mount.fileFetchRemote?.get(norm) ?? mount.fetchRemote;
    const res = await getOrFetchCachedContent({
      physicalKey: physKey,
      integrity,
      trustOrigin: trust,
      forceReload: reload,
      fetchRaw: async () => {
        const got = fetchRemote
          ? await fetchRemote(url, integrity)
          : await networkFetch({
              url,
              purpose: "file",
              foreground,
              ...(integrity ? { integrity } : {}),
            });
        const bytes = got?.bytes instanceof Uint8Array ? got.bytes : new TextEncoder().encode(String(got ?? ""));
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
      integrity,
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
        return { bytes };
      },
    });
    return decodeBytes(res.bytes);
  }

  // 4. Local disk file (strictly guarded by `allowsLocalDisk(trust)` and raw-byte integrity verification).
  if (entry.anchored_source?.kind === "local" && entry.anchored_source.path) {
    if (!allowsLocalDisk(trust) || (callerTrust !== null && !allowsLocalDisk(callerTrust))) {
      throw trustError(`Security policy blocked local disk read for ${norm} (trust: ${trust}).`);
    }
    const diskPath = entry.anchored_source.path;
    const sourceFor = mount.fileSourceFor?.get(norm) ?? mount.sourceFor;
    const res = await getOrFetchCachedContent({
      physicalKey: physKey,
      integrity,
      trustOrigin: trust,
      forceReload: reload,
      fetchRaw: async () => {
        let bytes = null;
        if (sourceFor) {
          const src = sourceFor(diskPath);
          if (src?.poolBytes) {
            const raw = await src.poolBytes(diskPath);
            if (raw) bytes = raw instanceof Uint8Array ? raw : new Uint8Array(raw);
          }
          if (!bytes && src?.files?.get?.(diskPath)) {
            const blob = await src.files.get(diskPath)();
            if (blob) bytes = new Uint8Array(await blob.arrayBuffer());
          }
        }
        if (!bytes && shell.readFile) {
          bytes = new Uint8Array(await shell.readFile(diskPath));
        }
        if (!bytes && sourceFor) {
          const src = sourceFor(diskPath);
          if (src?.open) {
            const opened = await src.open(reload);
            if (opened?.text !== undefined) bytes = new TextEncoder().encode(opened.text);
          }
        }
        if (!bytes) throw new Error(`Could not read ${diskPath}.`);
        return { bytes };
      },
    });
    return decodeBytes(res.bytes);
  }

  return null;
}

/** Resolve all target workspace paths referenced by an `IncludeRule` or `PackageRule`. */
function collectRuleTargets(rule) {
  if (!rule || typeof rule !== "object") return [];
  if (rule.kind === "direct" && rule.to) return [rule.to];
  if (rule.kind === "sections") return Object.values(rule.sections || {}).map((t) => t?.to).filter(Boolean);
  if (rule.kind === "versions") return Object.values(rule.versions || {}).filter(Boolean);
  return [];
}

/**
 * Scan one loaded file's `.include`/`.lib`/`include`/`ahdl_include` directives and active redirects
 * to discover directly reachable logical files for native Desktop builds (which cannot call back
 * into JS `source.read()` on demand), WITHOUT preloading unselected multi-version `candidates`.
 */
function discoverDirectDependencies(mount, compiled, lp, text, parentPhysicalPath = null) {
  const found = [];
  const ws = workspacePathOf(mount, lp);
  const incRedirects = compiled.buildContext.include_redirects || {};
  const pkgRedirects = compiled.buildContext.package_redirects || {};
  const manifestFiles = mount.manifest?.files || {};
  const entry = manifestFiles[lp];
  const dir = logicalDirname(lp);

  // Include & package redirect targets scoped to this file or scope root.
  for (const table of [incRedirects[ws], incRedirects[""], pkgRedirects[ws], pkgRedirects[""]]) {
    if (!table) continue;
    for (const rule of Object.values(table)) {
      for (const targetWs of collectRuleTargets(rule)) {
        const targetLp = logicalPathFromWorkspace(mount, targetWs);
        if (targetLp) found.push({ lp: targetLp, physicalPath: null });
      }
    }
  }

  // Resolve the calling file's actual physical directory for unlisted relative includes on disk.
  const entryPhysDir = isAbsoluteLocalPath(entry?.base_dir)
    ? entry.base_dir
    : (entry?.anchored_source?.kind === "local" && entry.anchored_source.path)
      ? localDirname(entry.anchored_source.path)
      : parentPhysicalPath
        ? localDirname(parentPhysicalPath)
        : (mount.base && !/^https?:\/\//i.test(mount.base))
          ? (dir ? joinLocalPath(mount.base, dir) : mount.base)
          : null;

  // Ordinary relative `.include` / `.lib` / `include` / `ahdl_include` directives.
  const lines = String(text || "").split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    const parsed = parseIncludeDirective(lines, i);
    if (!parsed?.target) continue;
    const key = normalizeIncludeKey(parsed.target);
    if (!key) continue;

    // 1. Check explicit redirect rule for this key first.
    const rule = incRedirects[ws]?.[key] ?? incRedirects[""]?.[key];
    if (rule) {
      for (const targetWs of collectRuleTargets(rule)) {
        const targetLp = logicalPathFromWorkspace(mount, targetWs);
        if (targetLp) found.push({ lp: targetLp, physicalPath: null });
      }
      continue;
    }

    // 2. Relative to entry's logical directory (or non-absolute base_dir).
    const relBase = (entry?.base_dir && !isAbsoluteLocalPath(entry.base_dir))
      ? normalizeLogicalPath(entry.base_dir)
      : dir;
    const relCandidate = normalizeLogicalPath(relBase ? `${relBase}/${key}` : key);
    if (relCandidate) {
      const unlistedPhysical = !Object.hasOwn(manifestFiles, relCandidate) && entryPhysDir
        ? joinLocalPath(entryPhysDir, key)
        : null;
      found.push({ lp: relCandidate, physicalPath: unlistedPhysical });
    }

    // 3. Per-file & scope-level `paths` within the mount.
    const allPaths = [...(entry?.paths || []), ...(mount.manifest?.paths || [])];
    for (const p of allPaths) {
      if (Array.isArray(p.for) && p.for.length && !p.for.includes("include")) continue;
      const pDir = normalizeLogicalPath(p.path || "");
      const direct = normalizeLogicalPath(pDir ? `${pDir}/${key}` : key);
      if (Object.hasOwn(manifestFiles, direct)) found.push({ lp: direct, physicalPath: null });
      if (p.subfolders) {
        const prefix = pDir ? `${pDir}/` : "";
        for (const cand of Object.keys(manifestFiles)) {
          if (cand.startsWith(prefix) && (cand === key || cand.endsWith(`/${key}`))) {
            found.push({ lp: cand, physicalPath: null });
          }
        }
      }
    }
  }
  return found;
}

/**
 * Resolve a physical disk path for a file of `mount` (only when local-disk-capable and writable).
 * For unlisted relative dependencies (e.g. `helper.inc` included from `src: "a/top.sp"` or custom
 * `baseDir`), prefers the active root entry's physical directory over `mount.base`.
 */
export function resolveMountPhysicalPath(mount, wsRootPath, docFilePath, callerTrust, unlistedPhysicalPaths = null) {
  if (!allowsLocalDisk(callerTrust)) return null;
  const fullWs = sourcePath({ path: wsRootPath }, { path: docFilePath }).replace(/^\/?<pool>(?=\/)/, "");
  const lp = logicalPathFromWorkspace(mount, fullWs);
  if (lp === null) return null;
  const entry = mount.manifest?.files?.[lp];
  if (entry) {
    const t = entry.trust ?? mount.manifest?.trust ?? "local-user";
    if (!allowsLocalDisk(t) || entry.source?.kind === "text" || entry.sha256) return null;
    if (entry.anchored_source?.kind === "local" && entry.anchored_source.path) {
      return entry.anchored_source.path;
    }
    return null;
  }
  if (unlistedPhysicalPaths?.has(lp)) return unlistedPhysicalPaths.get(lp);
  // Prefer the owning root entry's actual physical directory (handles `src: "a/top.sp"`, `baseDir`,
  // and newly created `.comment.rnl` files beside dissolved local entries).
  const rootLp = logicalPathFromWorkspace(mount, wsRootPath);
  if (rootLp) {
    const rootEntry = mount.manifest?.files?.[rootLp];
    const rootTrust = rootEntry?.trust ?? mount.manifest?.trust ?? "local-user";
    if (rootEntry && allowsLocalDisk(rootTrust)) {
      const rootDir = logicalDirname(rootLp);
      if (!rootDir || lp.startsWith(`${rootDir}/`)) {
        const relFromRoot = rootDir ? lp.slice(rootDir.length + 1) : lp;
        const rootPhysDir = (!isCommentFile(pathBasename(lp)) && isAbsoluteLocalPath(rootEntry.base_dir))
          ? rootEntry.base_dir
          : (rootEntry.anchored_source?.kind === "local" && rootEntry.anchored_source.path
              ? localDirname(rootEntry.anchored_source.path)
              : null);
        if (rootPhysDir) return joinLocalPath(rootPhysDir, relFromRoot);
      }
    }
  }
  const base = mount.fileBase?.get(lp) ?? mount.base;
  if (base && !/^https?:\/\//i.test(base) && allowsLocalDisk(mount.manifest?.trust ?? "local-user")) {
    return joinLocalPath(base, lp);
  }
  return null;
}

/** Resolve the host-normalized `PhysicalKey` for any listed or unlisted file inside `mount`. */
export function resolveMountPhysicalKey(mount, wsRootPath, docFilePath, callerTrust, unlistedPhysicalPaths = null) {
  const fullWs = sourcePath({ path: wsRootPath }, { path: docFilePath }).replace(/^\/?<pool>(?=\/)/, "");
  const lp = logicalPathFromWorkspace(mount, fullWs);
  if (lp !== null && Object.hasOwn(mount.manifest?.files || {}, lp)) {
    return physicalKeyOf(mount.manifest.files[lp], `${mount.mountId}:${lp}`);
  }
  const disk = resolveMountPhysicalPath(mount, wsRootPath, docFilePath, callerTrust, unlistedPhysicalPaths);
  if (disk) return `local:${normalizePhysicalPath(disk)}`;
  return `logical:${mount.mountId}:${fullWs}`;
}

/**
 * Create a live Viewer source bound to `(mountId, logicalPath)` with a freshly compiled
 * Format 3 `BuildContext`, lazy-safe preloading (zero unselected multi-version candidates),
 * strict per-source TrustOrigin isolation, real global PATHs, and physical disk/key identity.
 */
export async function createMountSource(mountId, logicalPath, {
  reload = false,
  globalPaths = null,
  configOverride = null,
  discoverUnlisted = false,
  offlineState = null,
} = {}) {
  const mount = mountStore.getMount(mountId);
  if (!mount) throw new Error(`Mount ${mountId} is not available.`);
  const norm = normalizeLogicalPath(logicalPath);
  const entryMeta = mount.manifest?.files?.[norm];
  const trust = entryMeta?.trust ?? mount.manifest?.trust ?? "local-user";
  const remote = isRemoteTrust(trust);
  const allowLocal = allowsLocalDisk(trust);
  const isolated = !allowLocal;
  const wsPath = workspacePathOf(mount, norm);
  const effectiveGlobalPaths = globalPaths ?? currentGlobalPaths();
  const callerBase = mount.fileBase?.get(norm)
    ?? (entryMeta?.anchored_source?.kind === "remote" ? entryMeta.anchored_source.url : mount.base)
    ?? "";

  // Compile rules first with user's actual defaults when manifest omits `autoInclude`/`includeStd`.
  const compiled = await mountStore.compileBuildContext(mountId, norm, {
    globalPaths: effectiveGlobalPaths,
    autoIncludeDefault: load("auto-include", true) === true,
    includeStdDefault: includeStd(),
    configOverride,
  });

  // Preload ONLY the entry, active primary binding targets (`b.entry`/`b.symbol`, NEVER unselected
  // `b.candidates`!), and compatible `pool` files.
  const preloadSet = new Set([norm]);
  for (const b of compiled.buildContext.bindings || []) {
    const bEntry = logicalPathFromWorkspace(mount, b.entry);
    if (bEntry) preloadSet.add(bEntry);
    if (b.symbol) {
      const bSym = logicalPathFromWorkspace(mount, b.symbol);
      if (bSym) preloadSet.add(bSym);
    }
  }
  for (const poolWs of compiled.buildContext.pool || []) {
    const lp = logicalPathFromWorkspace(mount, poolWs);
    if (lp) preloadSet.add(lp);
  }

  // Native Desktop core runs in Tauri backend without JS `source.read()` callbacks, so preload
  // transitively reachable ordinary `.include` / redirect targets (still excluding unselected candidates).
  const isNativeDesktop = shell.nativeCore === true;
  const discoverDeps = isNativeDesktop || (discoverUnlisted && allowLocal);
  const loadedTexts = {};
  const unlistedPhysicalPaths = new Map();
  const networkFailures = [];
  const seenFailureKeys = new Set();
  // Scoped strictly to this single open: once the user chooses "Stay offline", avoid re-prompting
  // for additional remote dependencies in the same open while keeping future opens interactive.
  const openOffline = offlineState && typeof offlineState === "object"
    ? offlineState
    : { stayedOffline: false };
  const recordNetworkFailure = (depLp, error) => {
    if (!error || error.stayedOffline === true) return;
    const depEntry = mount.manifest?.files?.[depLp];
    const isRemoteDep = Boolean(
      error instanceof NetworkFetchError
      || error.url
      || depEntry?.anchored_source?.kind === "remote",
    );
    if (!isRemoteDep) return;
    // Skip silent background `network-denied` when access is off without a foreground consent prompt.
    if (error.kind === "network-denied" && error.origin) return;
    const url = String(error.url || depEntry?.anchored_source?.url || "").trim();
    const key = url || `${depLp}:${error.kind || ""}`;
    if (seenFailureKeys.has(key)) return;
    seenFailureKeys.add(key);
    networkFailures.push({
      logicalPath: depLp,
      url,
      kind: typeof error.kind === "string" && error.kind ? error.kind : "fetch-failed",
      status: typeof error.status === "number" && Number.isFinite(error.status) ? error.status : null,
      message: error instanceof Error ? error.message : String(error),
    });
  };
  const visited = new Set();
  const queue = [...preloadSet].map((lp) => ({ lp, physicalPath: null }));

  while (queue.length > 0) {
    const { lp, physicalPath } = queue.shift();
    if (!lp || visited.has(lp)) continue;
    visited.add(lp);
    if (physicalPath && !Object.hasOwn(mount.manifest?.files || {}, lp)) {
      unlistedPhysicalPaths.set(lp, physicalPath);
    }
    try {
      const text = await readMountFileText(mount, lp, {
        reload,
        foreground: !openOffline.stayedOffline || isNetworkAllowed(),
        callerTrust: trust,
        callerBase,
        physicalPath,
      });
      if (typeof text === "string") {
        loadedTexts[workspacePathOf(mount, lp)] = text;
        if (discoverDeps) {
          for (const dep of discoverDirectDependencies(mount, compiled, lp, text, physicalPath)) {
            if (!visited.has(dep.lp)) queue.push(dep);
          }
        } else if (allowLocal) {
          for (const dep of discoverDirectDependencies(mount, compiled, lp, text, physicalPath)) {
            if (dep.physicalPath && !unlistedPhysicalPaths.has(dep.lp)) {
              unlistedPhysicalPaths.set(dep.lp, dep.physicalPath);
            }
          }
        }
      }
    } catch (error) {
      if (
        error?.stayedOffline === true
        || (openOffline.stayedOffline && !isNetworkAllowed() && error?.kind === "network-denied")
      ) {
        openOffline.stayedOffline = true;
        if (lp === norm) throw error;
        continue;
      }
      if (lp === norm || error?.kind === "integrity-mismatch" || error?.kind === "trust-denied") {
        throw error;
      }
      recordNetworkFailure(lp, error);
    }
  }

  if (loadedTexts[wsPath] === undefined) {
    throw new Error(`Could not read ${norm}.`);
  }

  // If L1 Session overrides redirect to loose Session items (non-mount files in `pool.js`),
  // inject their texts into `buildContext.files` when caller trust allows local files.
  const looseMap = allowLocal && mountId === SESSION_MOUNT_ID
    ? new Map(currentLooseSessionItems().map((item) => [item.path, item]))
    : new Map();
  if (looseMap.size > 0) {
    for (const rules of Object.values(compiled.buildContext.include_redirects || {})) {
      for (const rule of Object.values(rules || {})) {
        for (const targetWs of collectRuleTargets(rule)) {
          if (loadedTexts[targetWs] === undefined && looseMap.has(targetWs)) {
            const text = await readLooseItemText(looseMap.get(targetWs), reload);
            if (typeof text === "string") loadedTexts[targetWs] = text;
          }
        }
      }
    }
  }

  const buildContext = {
    ...compiled.buildContext,
    files: { ...compiled.buildContext.files, ...loadedTexts },
  };
  const readonly = remote || !allowLocal || entryMeta?.source?.kind === "text" || Boolean(entryMeta?.sha256);
  const diskPath = allowLocal && entryMeta?.anchored_source?.kind === "local" ? entryMeta.anchored_source.path : null;

  const read = async (reqPath, again = false) => {
    const clean = String(reqPath || "").replaceAll("\\", "/").replace(/^\/?<pool>(?=\/)/, "");
    if (Object.hasOwn(buildContext.files, clean) && !again) return buildContext.files[clean];
    const lp = logicalPathFromWorkspace(mount, clean);
    if (lp !== null) {
      try {
        const fallbackPhysical = !Object.hasOwn(mount.manifest?.files || {}, lp)
          ? resolveMountPhysicalPath(mount, wsPath, clean, trust, unlistedPhysicalPaths)
          : null;
        const text = await readMountFileText(mount, lp, {
          reload: again,
          foreground: !openOffline.stayedOffline || isNetworkAllowed(),
          callerTrust: trust,
          callerBase,
          physicalPath: fallbackPhysical,
        });
        if (typeof text === "string") {
          buildContext.files[clean] = text;
          if (fallbackPhysical) unlistedPhysicalPaths.set(lp, fallbackPhysical);
          if (allowLocal) {
            for (const dep of discoverDirectDependencies(mount, compiled, lp, text, fallbackPhysical)) {
              if (dep.physicalPath && !unlistedPhysicalPaths.has(dep.lp)) {
                unlistedPhysicalPaths.set(dep.lp, dep.physicalPath);
              }
            }
          }
          return text;
        }
      } catch (err) {
        if (err?.kind === "trust-denied") return null;
        if (
          err?.stayedOffline === true
          || (openOffline.stayedOffline && !isNetworkAllowed() && err?.kind === "network-denied")
        ) {
          openOffline.stayedOffline = true;
          if (lp === norm) throw err;
          return null;
        }
        const isRemoteDep = Boolean(
          err instanceof NetworkFetchError
          || err?.url
          || mount.manifest?.files?.[lp]?.anchored_source?.kind === "remote",
        );
        if (lp !== norm && err?.kind === "integrity-mismatch" && isRemoteDep) {
          recordNetworkFailure(lp, err);
          throw err;
        }
        if (lp !== norm && err?.kind !== "integrity-mismatch" && isRemoteDep) {
          recordNetworkFailure(lp, err);
          return null;
        }
        throw err;
      }
    }
    if (allowLocal && mountId === SESSION_MOUNT_ID && looseMap.has(clean)) {
      const text = await readLooseItemText(looseMap.get(clean), again);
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
    ...(isolated ? { isolated: true } : {}),
    ...(readonly ? { readonly: true } : {}),
    ...(diskPath ? { diskPath } : {}),
    buildContext,
    networkFailures,
    manifestFormats: compiled.formats,
    rulesVersion: compiled.rulesVersion,
    physicalPathOf: (docFilePath) => resolveMountPhysicalPath(mount, wsPath, docFilePath, trust, unlistedPhysicalPaths),
    physicalKeyOf: (docFilePath) => resolveMountPhysicalKey(mount, wsPath, docFilePath, trust, unlistedPhysicalPaths),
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
 * Apply L1 Session include overrides (targeting EITHER loose Session items OR mounted/dissolved
 * Session files) onto a plain non-mount Session `source`, enforcing per-source trust isolation
 * and recomputing `rulesVersion`.
 */
export async function applyPlainSessionOverrides(source) {
  const entry = entrySource(source);
  if (!entry || entry.mountId) return false;
  const session = mountStore.getSession();
  const byFile = mountStore.getMountOverrides(SESSION_MOUNT_ID);
  const callerTrust = entry.trust || (entry.remote ? "remote" : "local-user");
  const allowLocal = allowsLocalDisk(callerTrust);
  const looseMap = new Map(currentLooseSessionItems().map((item) => [item.path, item]));

  const includeRedirects = {};
  const injectedFiles = {};
  const mapTarget = async (rawTo) => {
    const clean = String(rawTo || "").replaceAll("\\", "/");
    const isWinDrive = /^[A-Za-z]:\//.test(clean);
    // Check if target is a mounted/dissolved Session file (`lp` or `/session/<lp>`).
    const sessionLp = clean.startsWith("/session/")
      ? normalizeLogicalPath(clean.slice("/session/".length))
      : (!clean.startsWith("/") && !isWinDrive && Object.hasOwn(session.manifest.files || {}, normalizeLogicalPath(clean)))
        ? normalizeLogicalPath(clean)
        : null;
    if (sessionLp && Object.hasOwn(session.manifest.files || {}, sessionLp)) {
      const targetMeta = session.manifest.files[sessionLp];
      const targetTrust = targetMeta?.trust ?? session.manifest.trust ?? "local-user";
      if (!isTrustCompatible(callerTrust, targetTrust)) {
        throw trustError(`Cross-trust reference blocked: Session file cannot redirect to "${sessionLp}" (${targetTrust}).`);
      }
      const targetWs = workspacePathOf(session, sessionLp);
      const text = await readMountFileText(session, sessionLp, { callerTrust });
      if (typeof text === "string") injectedFiles[targetWs] = text;
      return targetWs;
    }
    const rooted = (clean.startsWith("/") || isWinDrive) ? clean : `/${normalizeLogicalPath(clean)}`;
    if (!allowLocal) {
      throw trustError(`Cross-trust reference blocked: remote source cannot redirect to local file "${rooted}".`);
    }
    if (looseMap.has(rooted)) {
      const text = await readLooseItemText(looseMap.get(rooted), false);
      if (typeof text === "string") injectedFiles[rooted] = text;
    }
    return rooted;
  };

  if (byFile) {
    for (const [lp, table] of byFile.entries()) {
      if (!table.include || !Object.keys(table.include).length) continue;
      const fromWs = (lp.startsWith("/") || /^[A-Za-z]:\//.test(lp)) ? lp : `/${lp}`;
      const mapped = {};
      for (const [k, r] of Object.entries(table.include)) {
        if (r.kind === "direct") {
          mapped[k] = { ...r, to: await mapTarget(r.to) };
        } else if (r.kind === "sections") {
          const sections = {};
          for (const [sec, t] of Object.entries(r.sections || {})) {
            sections[sec] = { ...t, to: await mapTarget(t.to) };
          }
          mapped[k] = { kind: "sections", sections };
        }
      }
      if (Object.keys(mapped).length) includeRedirects[fromWs] = mapped;
    }
  }

  const baseCtx = { ...(entry.buildContext || {}) };
  if (Object.keys(includeRedirects).length) {
    baseCtx.include_redirects = includeRedirects;
    baseCtx.files = { ...(baseCtx.files || {}), ...injectedFiles };
    entry.buildContext = baseCtx;
    entry.rulesVersion = await effectiveRulesVersion({
      trust: callerTrust,
      include_redirects: includeRedirects,
      files_keys: Object.keys(injectedFiles).sort(),
    });
  } else {
    delete baseCtx.include_redirects;
    if (Object.keys(baseCtx).length) entry.buildContext = baseCtx;
    else delete entry.buildContext;
    delete entry.rulesVersion;
  }
  return true;
}

/** Check whether an operation initiated under `callerTrust` may open or navigate to `lp` in `mount`. */
function isTargetTrustAllowed(mount, lp, callerTrust, explicitIncoming = false) {
  const norm = normalizeLogicalPath(lp);
  const meta = mount?.manifest?.files?.[norm];
  if (!meta) return false;
  const targetTrust = meta.trust ?? mount.manifest?.trust ?? "local-user";
  if (!allowsLocalDisk(callerTrust)) {
    if (!isTrustCompatible(callerTrust, targetTrust)) return false;
    if (meta.anchored_source?.kind === "local") return false;
    return true;
  }
  if (explicitIncoming) return true;
  return isTrustCompatible(callerTrust, targetTrust);
}

/**
 * Navigate to the initial `config.file` / `config.level` of a manifest (without confirmation prompt).
 * Handles both `config.level` (with optional `config.file`) AND `config.file`-only manifests,
 * strictly enforcing `callerTrust` compatibility so restricted manifests never navigate into local files.
 */
async function navigateMountLocation(
  mount,
  cfg,
  callerTrust = null,
  { reportedFailures = null, reportNetworkErrors = true, offlineState = null } = {},
) {
  if (!mount || !cfg) return;
  const effectiveTrust = callerTrust
    ?? (mount.activeEntry ? mount.manifest?.files?.[mount.activeEntry]?.trust : null)
    ?? mount.manifest?.trust
    ?? "local-user";
  if (cfg.file) {
    const normFile = normalizeLogicalPath(cfg.file);
    if (!isTargetTrustAllowed(mount, normFile, effectiveTrust, false)) {
      return;
    }
  }
  if (cfg.level) {
    const fileWs = cfg.file ? workspacePathOf(mount, cfg.file) : null;
    await showLevel(cfg.level, fileWs);
    return;
  }
  if (cfg.file) {
    const normFile = normalizeLogicalPath(cfg.file);
    const fileWs = workspacePathOf(mount, normFile);
    if (doc?.files?.length) {
      const idx = doc.files.findIndex((f) => sourcePath(doc, f).replace(/^\/?<pool>(?=\/)/, "") === fileWs);
      if (idx > 0) {
        await navigate({ file: idx });
        return;
      }
      if (idx === 0) {
        showFile(0);
        return;
      }
    }
    if (Object.hasOwn(mount.manifest?.files || {}, normFile) && mount.activeEntry !== normFile) {
      await openMountEntry(mount.mountId, normFile, {
        navigateLocation: false,
        promptDisplay: false,
        reportNetworkErrors,
        reportedFailures,
        offlineState,
      });
    }
  }
}

/**
 * Apply the 3-part `config` lifecycle of a mounted Format 3 library after its entry opens:
 *   1. `config.file` / `config.level`: navigate immediately with NO confirmation prompt.
 *   2. `config.auto_include` / `config.include_std`: already scoped inside `buildContext`.
 *   3. `config.display`: prompt ONCE on first entry; restored on leave, re-applied on re-enter.
 */
export async function applyMountConfig(
  mount,
  { navigateLocation = true, promptDisplay = true, reportedFailures = null, reportNetworkErrors = true, offlineState = null } = {},
) {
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
  if (navigateLocation && (cfg.level || cfg.file)) {
    const activeTrust = (mount.activeEntry ? mount.manifest?.files?.[mount.activeEntry]?.trust : null)
      ?? mount.manifest?.trust
      ?? "local-user";
    await navigateMountLocation(mount, cfg, activeTrust, { reportedFailures, reportNetworkErrors, offlineState });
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
  reportNetworkErrors = true,
  reportedFailures = null,
  offlineState = null,
  configOverride = null,
  options = {},
} = {}) {
  const mount = mountStore.getMount(mountId);
  const norm = normalizeLogicalPath(logicalPath);
  if (!mount || !Object.hasOwn(mount.manifest?.files || {}, norm)) return false;
  const openOffline = offlineState && typeof offlineState === "object"
    ? offlineState
    : { stayedOffline: false };
  const source = await createMountSource(mountId, norm, {
    reload: fresh,
    configOverride,
    offlineState: openOffline,
  });
  // Guard against concurrent removal of the file or library while async fetches were pending.
  if (mountStore.getMount(mountId) !== mount || !Object.hasOwn(mount.manifest?.files || {}, norm)) {
    return false;
  }
  const ok = await openSource(source, keep, edited, fresh, navigation, null, confirmed, options);
  const stillMounted = mountStore.getMount(mountId) === mount && Object.hasOwn(mount.manifest?.files || {}, norm);
  const seenReported = reportedFailures instanceof Set ? reportedFailures : new Set();
  if (ok && stillMounted) {
    mount.activeEntry = norm;
    await applyMountConfig(mount, {
      navigateLocation,
      promptDisplay,
      reportedFailures: seenReported,
      reportNetworkErrors,
      offlineState: openOffline,
    });
  }
  const ownsDisplay = Boolean(ok) || entrySource(currentSource()) === source;
  if (
    stillMounted
    && ownsDisplay
    && reportNetworkErrors !== false
    && !options?.silentError
    && !shell.embed
    && !shell.panel
    && source.networkFailures?.length > 0
  ) {
    const freshFailures = source.networkFailures.filter((failure) => {
      const key = `${failure.logicalPath}\0${failure.url}\0${failure.kind || ""}\0${failure.status ?? ""}`;
      if (seenReported.has(key)) return false;
      seenReported.add(key);
      return true;
    });
    if (freshFailures.length > 0) {
      await inform({
        title: m("Remote Resource Error"),
        paragraphs: [
          m("Some remote dependencies could not be loaded:"),
          ...freshFailures.flatMap((failure) => formatNetworkFailureParagraphs(failure, {
            label: failure.logicalPath,
            url: failure.url,
          })),
        ],
      });
    }
  }
  return Boolean(ok);
}

/** Choose an entry when a mounted Format 3 library exposes multiple `entries`. */
export async function chooseMountEntry(mount, forcePrompt = false) {
  const entries = mount.manifest?.entries?.length
    ? mount.manifest.entries
    : Object.keys(mount.manifest?.files || {});
  if (!entries.length) return null;
  if (!forcePrompt && entries.length === 1) return entries[0];
  const title = mountDisplayName(mount, locale());
  const picked = await choose({
    title: m("Choose Entry"),
    text: m`${title} offers ${entries.length} entries to open.`,
    items: entries.map((lp) => {
      const label = mount.manifest.files?.[lp]?.label;
      return { label: label ? `${label} (${lp})` : lp, value: lp };
    }),
    filter: entries.length > 8,
  });
  return picked ?? null;
}

/**
 * Parse/merge a Format 3 (or adapted F1/F2) manifest via the single-authority Rust engine
 * and mount it strictly according to `manifest.kind` (`"library"` -> L2 isolated;
 * `"session"` -> L1 session merge via Rust `mergeManifests`), with NO mode-choice popup.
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
  const rawText = typeof text === "string" ? text : JSON.stringify(text);
  let rawJson = null;
  try { rawJson = JSON.parse(rawText); } catch { rawJson = null; }

  const isFormat3Session = Boolean(
    rawJson && typeof rawJson === "object" && rawJson.format === 3
    && (rawJson.kind === undefined || rawJson.kind === "session"),
  );

  let mount;
  let manifest;
  let kind;
  let oneShotConfig = null;
  let leaveConfirmed = false;

  // Before mutating `session` with a Session merge, confirm leaving unsaved edits whenever
  // we will open/switch entries or the incoming patch touches an active dirty Session file.
  const confirmBeforeSessionMerge = async () => {
    const dirty = [...dirtyPaths(), ...unappliedPaths()];
    if (!dirty.length) return true;
    let touchesDirtySession = false;
    if (!open && rawJson?.files && typeof rawJson.files === "object" && doc) {
      const activeSrc = entrySource(currentSource());
      if (activeSrc?.mountId === SESSION_MOUNT_ID) {
        const sessionMount = mountStore.getSession();
        const incomingKeys = new Set(Object.keys(rawJson.files).map(normalizeLogicalPath));
        if (activeSrc.logicalPath && incomingKeys.has(normalizeLogicalPath(activeSrc.logicalPath))) {
          touchesDirtySession = true;
        } else {
          for (const p of dirty) {
            const ws = sourcePath(doc, { path: p }).replace(/^\/?<pool>(?=\/)/, "");
            const lp = logicalPathFromWorkspace(sessionMount, ws);
            if (lp && incomingKeys.has(lp)) {
              touchesDirtySession = true;
              break;
            }
          }
        }
      }
    }
    if (!open && !touchesDirtySession) return true;
    const ok = await confirmLeave(m("open another file"));
    if (ok) leaveConfirmed = true;
    return ok;
  };

  if (isFormat3Session) {
    kind = "session";
    if (!(await confirmBeforeSessionMerge())) {
      const session = mountStore.getSession();
      return { mount: session, manifest: session.manifest, opened: false, cancelled: true };
    }
    const res = await mountStore.mergeSessionLayer({
      input: rawText,
      origin,
      base,
      archiveId,
      readers,
      sourceFor,
      fetchRemote,
      mergeManifests: mergeManifestsViaRust,
    });
    mount = res.mount;
    manifest = res.manifest;
    oneShotConfig = res.oneShotConfig;
  } else {
    manifest = await parseManifestViaRust({ input: rawText, origin, base, archiveId });
    kind = manifest.kind || "session";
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
      if (!(await confirmBeforeSessionMerge())) {
        const session = mountStore.getSession();
        return { mount: session, manifest: session.manifest, opened: false, cancelled: true };
      }
      const res = await mountStore.mergeSessionLayer({
        input: rawText,
        origin,
        base,
        archiveId,
        readers,
        sourceFor,
        fetchRemote,
        mergeManifests: mergeManifestsViaRust,
      });
      mount = res.mount;
      manifest = res.manifest;
      oneShotConfig = res.oneShotConfig;
    }
  }

  if (!open) return { mount, manifest, opened: false };

  const incomingTrust = trustFromOrigin(origin);
  let entryPath = null;
  if (kind === "library") {
    entryPath = await chooseMountEntry(mount, false);
  } else {
    const incomingEntries = Array.isArray(rawJson?.entries)
      ? rawJson.entries
          .map(normalizeLogicalPath)
          .filter((p) => isTargetTrustAllowed(mount, p, incomingTrust, true))
      : [];
    const incomingFiles = rawJson?.files && typeof rawJson.files === "object"
      ? Object.entries(rawJson.files)
          .filter(([, v]) => v !== null)
          .map(([k]) => normalizeLogicalPath(k))
          .filter((p) => isTargetTrustAllowed(mount, p, incomingTrust, true))
      : [];
    const compatManifestEntries = (manifest.entries || [])
      .map(normalizeLogicalPath)
      .filter((p) => isTargetTrustAllowed(mount, p, incomingTrust, false));
    const compatAllFiles = Object.keys(manifest.files || {})
      .filter((p) => isTargetTrustAllowed(mount, p, incomingTrust, false));
    const hadExplicitEntries = Array.isArray(rawJson?.entries) && rawJson.entries.length > 0;
    entryPath = hadExplicitEntries
      ? (incomingEntries[0] ?? null)
      : (compatManifestEntries[0] ?? incomingFiles[0] ?? compatAllFiles[0] ?? null);
  }
  if (!entryPath) {
    if (kind === "session") mountStore.consumeSessionOneShotConfig();
    return { mount, manifest, opened: false };
  }

  const reportedFailures = new Set();
  const offlineState = { stayedOffline: false };
  const opened = await openMountEntry(mount.mountId, entryPath, {
    confirmed: leaveConfirmed,
    navigateLocation: kind === "library",
    promptDisplay: kind === "library",
    reportedFailures,
    offlineState,
    configOverride: kind === "session" ? oneShotConfig : null,
  });

  // For `kind: "session"`, apply one-shot location & display once, then clear one-shot config.
  if (kind === "session") {
    mountStore.consumeSessionOneShotConfig();
    if (opened && oneShotConfig) {
      if (oneShotConfig.level || oneShotConfig.file) {
        await navigateMountLocation(mount, oneShotConfig, incomingTrust, { reportedFailures, offlineState });
      }
      if (oneShotConfig.display && Object.keys(oneShotConfig.display).length > 0) {
        const sessionPaths = new Set(
          Object.keys(manifest.files || {})
            .filter((lp) => isTargetTrustAllowed(mount, lp, incomingTrust, false))
            .map((lp) => workspacePathOf(mount, lp)),
        );
        await offerDisplay(
          oneShotConfig.display,
          `session-manifest:${name}:${Date.now()}`,
          oneShotConfig.display_ignored || [],
          (p) => sessionPaths.has(p),
        );
      }
    }
  }
  return { mount, manifest, opened, entryPath };
}

/**
 * Rebuild the currently displayed mount document after session overrides, manifest JSON edits,
 * explicit reload, or PATH/setting changes, preserving only edits whose `PhysicalKey` still matches.
 */
export async function rebuildActiveMount({
  keepDirty = true,
  reload = false,
  useEdits = true,
  navigation = null,
  targetLogicalPath = null,
  silentError = false,
  rejectReboundDirty = false,
} = {}) {
  const src = entrySource(currentSource());
  if (!src?.mountId || !src?.logicalPath) return false;
  const mount = mountStore.getMount(src.mountId);
  if (!mount) return false;
  const lp = targetLogicalPath ?? src.logicalPath;
  const bound = doc ? bindings.get(doc) : null;
  const bind = bound ? { subckt: bound.subckt, params: bound.given } : undefined;
  const nextSource = await createMountSource(src.mountId, lp, {
    reload,
    discoverUnlisted: rejectReboundDirty,
  });
  if (rejectReboundDirty && doc) {
    const rebound = [];
    for (const [pk, info] of dirtyByPhysicalKey().entries()) {
      const ws = sourcePath(doc, { path: info.path }).replace(/^\/?<pool>(?=\/)/, "");
      const dirtyLp = logicalPathFromWorkspace(mount, ws);
      if (!dirtyLp) continue;
      const nextPk = nextSource.physicalKeyOf?.(ws) ?? null;
      if (nextPk !== pk) rebound.push(dirtyLp);
    }
    if (rebound.length > 0) {
      throw new Error(
        m`Cannot apply manifest changes: ${rebound.join(", ")} has unsaved edits and its physical source changed or was removed. Save or discard edits first.`,
      );
    }
  }
  let edited = undefined;
  if (useEdits) {
    const rawEdits = changes(true);
    const filteredEdits = {};
    for (const [editPath, editText] of Object.entries(rawEdits)) {
      const oldPk = physicalKeyOfBuffer(editPath);
      const oldWs = doc?.path ? sourcePath(doc, { path: editPath }).replace(/^\/?<pool>(?=\/)/, "") : editPath;
      const nextPk = nextSource.physicalKeyOf?.(oldWs) ?? null;
      if (oldPk && (!nextPk || oldPk !== nextPk)) continue;
      filteredEdits[editPath] = editText;
    }
    edited = filteredEdits;
  }
  const ok = await openSource(nextSource, true, edited, reload, navigation, null, true, {
    oneLine: true,
    keepDirty: useEdits && keepDirty,
    silentError,
    ...(bind ? { bind, bound } : {}),
  });
  if (ok) mount.activeEntry = normalizeLogicalPath(lp);
  return Boolean(ok);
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
