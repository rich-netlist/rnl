// Unified Format 3 library mount store, identity helpers, session overrides,
// visual ordering, BuildContext compilation, and transactional Dissolve into Session.
// Pure state/logic module (no DOM dependencies) so Node tests can verify every
// invariant directly against the Rust rnl-manifest engine.

import { effectiveRulesVersion } from "./file-results.js";

export const SESSION_MOUNT_ID = "session";

const LOCAL_TRUSTS = new Set(["local-user", "local-agent"]);
const ENV_FALLBACK_TRUSTS = new Set(["local-user", "local-agent", "builtin"]);

/** Whether a resource with `trust` may read local filesystem paths. */
export const allowsLocalDisk = (trust) => LOCAL_TRUSTS.has(trust);

/** Whether builds of a resource with `trust` may search global PATH / bundled public packages. */
export const allowsGlobalEnvFallback = (trust) => ENV_FALLBACK_TRUSTS.has(trust);

/** Whether `trust` is a remote network origin. */
export const isRemoteTrust = (trust) => trust === "remote";

/** Whether `trust` is isolated from local disk and global PATH. */
export const isRestrictedTrust = (trust) => !allowsGlobalEnvFallback(trust);

/** Human-readable trust badge label for details cards and dialogs. */
export function trustLabel(trust) {
  switch (trust) {
    case "local-user": return "Local (user)";
    case "local-agent": return "Local (agent)";
    case "remote": return "Remote (HTTPS)";
    case "offline-archive": return "Offline archive";
    case "embed-inline": return "Embedded inline";
    case "panel-snapshot": return "Panel snapshot";
    case "builtin": return "Built-in";
    default: return String(trust || "Local (user)");
  }
}

/** Normalize a logical relative path (`/`-separated, no leading `./` or `/`). */
export function normalizeLogicalPath(path) {
  if (typeof path !== "string") return "";
  const parts = [];
  for (const seg of path.replaceAll("\\", "/").split("/")) {
    if (!seg || seg === ".") continue;
    if (seg === ".." && parts.length && parts[parts.length - 1] !== "..") parts.pop();
    else parts.push(seg);
  }
  return parts.join("/");
}

/** Directory name of a normalized logical path (`""` at root). */
export function logicalDirname(path) {
  const norm = normalizeLogicalPath(path);
  const slash = norm.lastIndexOf("/");
  return slash < 0 ? "" : norm.slice(0, slash);
}

/** Basename of a logical or workspace path. */
export function pathBasename(path) {
  const norm = String(path || "").replaceAll("\\", "/").replace(/\/+$/, "");
  const slash = norm.lastIndexOf("/");
  return slash < 0 ? norm : norm.slice(slash + 1);
}

/** Normalize an include directive key as `rnl-manifest::normalize_include_key` does. */
export function normalizeIncludeKey(raw) {
  let text = String(raw ?? "").trim();
  if ((text.startsWith('"') && text.endsWith('"')) || (text.startsWith("'") && text.endsWith("'"))) {
    text = text.slice(1, -1).trim();
  }
  text = text.replaceAll("\\", "/");
  while (text.startsWith("./")) text = text.slice(2);
  return text;
}

/** Logical identity tuple `(mountId, logicalPath)`. */
export function logicalFileId(mountId, logicalPath) {
  const norm = normalizeLogicalPath(logicalPath);
  return { mountId, logicalPath: norm, key: `${mountId}\0${norm}` };
}

/**
 * Physical identity key (`PhysicalKey`) derived from an entry's immutable `anchored_source`.
 * Separate from logical path so two logical entries pointing to the same physical file
 * share draft/cache identity without conflating mount-scoped rules.
 */
export function physicalKeyOf(entry, fallback = "") {
  const src = entry?.anchored_source;
  if (!src || typeof src !== "object") return fallback ? `logical:${fallback}` : "";
  switch (src.kind) {
    case "local": return `local:${src.path}`;
    case "remote": return `remote:${src.url}`;
    case "archive": return `archive:${src.archive_id ?? 0}:${src.member}`;
    case "inline": return `inline:${src.sha256 || fallback}`;
    case "builtin": return `builtin:${src.path}`;
    default: return fallback ? `logical:${fallback}` : "";
  }
}

/** Human-readable physical location text for inspector details cards. */
export function physicalDisplayOf(entry) {
  const src = entry?.anchored_source;
  if (!src || typeof src !== "object") {
    if (entry?.source?.kind === "src") return entry.source.value;
    if (entry?.source?.kind === "text") return "(inline text)";
    if (entry?.source?.kind === "member") return `archive:${entry.source.member}`;
    return "(default)";
  }
  switch (src.kind) {
    case "local": return src.path;
    case "remote": return src.url;
    case "archive": return `archive#${src.archive_id ?? 0}:${src.member}`;
    case "inline": return `(inline text, ${src.sha256 ? src.sha256.slice(0, 12) : "in memory"})`;
    case "builtin": return src.path;
    default: return "(unknown)";
  }
}

/** Extract a localized string from a Rust `LocalizedText` (`string` or `{ en, zh, ... }`). */
export function localizedText(value, lang = "en") {
  if (typeof value === "string") return value;
  if (value && typeof value === "object") {
    if (lang && typeof value[lang] === "string" && value[lang]) return value[lang];
    if (typeof value.en === "string" && value.en) return value.en;
    for (const v of Object.values(value)) if (typeof v === "string" && v) return v;
  }
  return "";
}

/** Display title for a mounted library header. */
export function mountDisplayName(mount, lang = "en") {
  if (!mount) return "";
  const title = localizedText(mount.manifest?.name, lang);
  if (title) return title;
  if (mount.manifest?.id) return mount.manifest.id;
  if (mount.name) return mount.name;
  return mount.mountId;
}

/** Workspace path for a logical file or directory inside `mount`. */
export function workspacePathOf(mount, logicalPath) {
  const root = (mount?.workspaceRoot || `/${mount?.mountId || "session"}`).replaceAll("\\", "/").replace(/\/+$/, "");
  const norm = normalizeLogicalPath(logicalPath);
  if (!norm) return root || "/";
  return `${root}/${norm}`;
}

/** Reverse map a workspace path back to its logical path inside `mount`, or null if outside. */
export function logicalPathFromWorkspace(mount, wsPath) {
  if (typeof wsPath !== "string") return null;
  const clean = wsPath.replaceAll("\\", "/").replace(/^\/?<pool>(?=\/)/, "");
  const root = (mount?.workspaceRoot || `/${mount?.mountId || "session"}`).replaceAll("\\", "/").replace(/\/+$/, "");
  const prefix = `${root}/`;
  if (clean.startsWith(prefix)) return normalizeLogicalPath(clean.slice(prefix.length));
  if (clean === root) return "";
  return null;
}

/** Whether any key in `keys` is a JS array-index integer string (e.g. `"0"`, `"1"`, `"42"`). */
export function hasNumericFileKeys(keys) {
  return keys.some((k) => /^(?:0|[1-9]\d*)$/.test(k) && Number(k) < 0xffffffff);
}

/** Count redirect rules in a `RedirectTable`. */
function countTableRules(table) {
  if (!table || typeof table !== "object") return 0;
  return Object.keys(table.include || {}).length
    + Object.keys(table.package || {}).length
    + Object.keys(table.subckt || {}).length;
}

/** Count all scope-level and per-file redirect rules in a Rust `Manifest`. */
export function countRedirects(manifest) {
  if (!manifest) return 0;
  let total = countTableRules(manifest.redirects);
  for (const entry of Object.values(manifest.files || {})) total += countTableRules(entry?.redirects);
  return total;
}

/** Produce a compact read-only summary of a manifest's `paths`, `redirects`, and `config`. */
export function summarizeRules(manifest, overridesForMount = null) {
  const paths = [];
  for (const p of manifest?.paths || []) {
    paths.push({
      scope: "library",
      path: p.path || p.anchored || ".",
      subfolders: !!p.subfolders,
      forUsages: Array.isArray(p.for) ? p.for.slice() : ["include", "package", "autoInclude"],
      trust: p.trust || manifest?.trust || "local-user",
    });
  }
  const redirects = [];
  const pushTable = (scopeLabel, table, sourceKind = "manifest") => {
    if (!table) return;
    for (const [match, rule] of Object.entries(table.include || {})) {
      if (rule.kind === "direct") {
        redirects.push({
          scope: scopeLabel, kind: "include", match,
          target: rule.to, section: rule.section, sourceKind,
        });
      } else if (rule.kind === "sections") {
        for (const [sec, t] of Object.entries(rule.sections || {})) {
          redirects.push({
            scope: scopeLabel, kind: "include", match: `${match} (${sec})`,
            target: t.to, section: t.section, sourceKind,
          });
        }
      }
    }
    for (const [pkg, rule] of Object.entries(table.package || {})) {
      if (rule.kind === "direct") {
        redirects.push({ scope: scopeLabel, kind: "package", match: pkg, target: rule.to, sourceKind });
      } else if (rule.kind === "versions") {
        for (const [ver, to] of Object.entries(rule.versions || {})) {
          redirects.push({ scope: scopeLabel, kind: "package", match: `${pkg}@${ver}`, target: to, sourceKind });
        }
      }
    }
    for (const [master, rule] of Object.entries(table.subckt || {})) {
      if (rule.kind === "single") {
        redirects.push({
          scope: scopeLabel, kind: "subckt", match: master,
          target: rule.to, definition: rule.definition, label: rule.label, sourceKind,
        });
      } else if (rule.kind === "multi") {
        const list = rule.candidates || [];
        const primary = list[0];
        redirects.push({
          scope: scopeLabel, kind: "subckt", match: master,
          target: primary?.to || "", definition: primary?.definition,
          label: primary?.label, candidatesCount: list.length, sourceKind,
        });
      }
    }
  };
  pushTable("library", manifest?.redirects, "manifest");
  for (const [lp, entry] of Object.entries(manifest?.files || {})) {
    for (const p of entry?.paths || []) {
      paths.push({
        scope: lp,
        path: p.path || p.anchored || ".",
        subfolders: !!p.subfolders,
        forUsages: Array.isArray(p.for) ? p.for.slice() : ["include", "package", "autoInclude"],
        trust: p.trust || entry.trust || manifest?.trust || "local-user",
      });
    }
    pushTable(lp, entry?.redirects, "manifest");
  }
  if (overridesForMount instanceof Map) {
    for (const [lp, table] of overridesForMount.entries()) {
      pushTable(lp, table, "override");
    }
  }
  const cfg = manifest?.config || {};
  const configFlags = [];
  if (cfg.file) configFlags.push(`file=${cfg.file}`);
  if (cfg.level) configFlags.push(`level=${cfg.level}`);
  if (typeof cfg.auto_include === "boolean") configFlags.push(`autoInclude=${cfg.auto_include}`);
  if (typeof cfg.include_std === "boolean") configFlags.push(`includeStd=${cfg.include_std}`);
  if (cfg.display && Object.keys(cfg.display).length > 0) {
    configFlags.push(`display(${Object.keys(cfg.display).length})`);
  }
  return {
    pathCount: paths.length,
    redirectCount: redirects.length,
    hasConfig: configFlags.length > 0,
    configFlags,
    paths,
    redirects,
  };
}

/** Deep clone a plain JSON-safe value. */
const clone = (value) => (value === undefined ? undefined : structuredClone(value));

/** Convert an internal Rust `IncludeRule` back to clean Format 3 JSON form. */
function includeRuleToJson(rule) {
  if (!rule) return undefined;
  if (rule.kind === "direct") {
    if (rule.section === undefined) return rule.to;
    return { to: rule.to, section: rule.section };
  }
  if (rule.kind === "sections") {
    const out = {};
    for (const [sec, t] of Object.entries(rule.sections || {})) {
      out[sec] = t.section === undefined ? t.to : { to: t.to, section: t.section };
    }
    return { sections: out };
  }
  return rule;
}

/** Convert an internal Rust `PackageRule` back to clean Format 3 JSON form. */
function packageRuleToJson(rule) {
  if (!rule) return undefined;
  if (rule.kind === "direct") return rule.to;
  if (rule.kind === "versions") return { versions: { ...(rule.versions || {}) } };
  return rule;
}

/** Convert an internal Rust `SubcktRule` back to clean Format 3 JSON form. */
function subcktRuleToJson(rule) {
  if (!rule) return undefined;
  const targetToJson = (t) => {
    if (!t.definition && !t.symbol && !t.label) return t.to;
    const obj = { to: t.to };
    if (t.definition) obj.definition = t.definition;
    if (t.symbol) obj.symbol = t.symbol;
    if (t.label) obj.label = t.label;
    return obj;
  };
  if (rule.kind === "single") return targetToJson(rule);
  if (rule.kind === "multi") return (rule.candidates || []).map(targetToJson);
  return rule;
}

/** Convert a Rust `RedirectTable` back to clean Format 3 JSON form, or undefined when empty. */
function redirectTableToJson(table) {
  if (!table) return undefined;
  const out = {};
  if (table.include && Object.keys(table.include).length) {
    out.include = Object.fromEntries(Object.entries(table.include).map(([k, v]) => [k, includeRuleToJson(v)]));
  }
  if (table.package && Object.keys(table.package).length) {
    out.package = Object.fromEntries(Object.entries(table.package).map(([k, v]) => [k, packageRuleToJson(v)]));
  }
  if (table.subckt && Object.keys(table.subckt).length) {
    out.subckt = Object.fromEntries(Object.entries(table.subckt).map(([k, v]) => [k, subcktRuleToJson(v)]));
  }
  return Object.keys(out).length ? out : undefined;
}

/** Convert a Rust `PathEntry` back to clean Format 3 JSON form. */
function pathEntryToJson(entry) {
  const allThree = Array.isArray(entry.for)
    && entry.for.length === 3
    && entry.for.includes("include")
    && entry.for.includes("package")
    && entry.for.includes("autoInclude");
  if (!entry.subfolders && allThree) return entry.path;
  const out = { path: entry.path };
  if (entry.subfolders) out.subfolders = true;
  if (!allThree && Array.isArray(entry.for)) out.for = entry.for.slice();
  return out;
}

/** Convert a Rust `FileEntry` back to clean Format 3 JSON form. */
function fileEntryToJson(entry, logicalPath) {
  const out = {};
  if (entry.source?.kind === "src") out.src = entry.source.value;
  else if (entry.source?.kind === "text") out.text = entry.source.text;
  else if (entry.source?.kind === "member") {
    out.member = entry.source.member;
    if (entry.source.origin_url) out.originUrl = entry.source.origin_url;
  } else if (entry.anchored_source?.kind === "remote" && entry.anchored_source.url) {
    out.src = entry.anchored_source.url;
  } else if (entry.anchored_source?.kind === "local" && entry.anchored_source.path && entry.anchored_source.path !== logicalPath) {
    // Keep relative `src` omitted if it matches logicalPath; preserve explicit `src` only when given.
  }
  if (entry.base_dir) out.baseDir = entry.base_dir;
  if (entry.sha256) out.sha256 = entry.sha256;
  if (typeof entry.size === "number") out.size = entry.size;
  if (entry.format) out.format = entry.format;
  if (Array.isArray(entry.definitions)) out.definitions = entry.definitions.slice();
  if (entry.symbol) out.symbol = entry.symbol;
  if (entry.label) out.label = entry.label;
  if (Array.isArray(entry.paths) && entry.paths.length) out.paths = entry.paths.map(pathEntryToJson);
  const redirects = redirectTableToJson(entry.redirects);
  if (redirects) out.redirects = redirects;
  return out;
}

/**
 * Serialize a canonical Rust `Manifest` into clean Format 3 JSON for editing or validation.
 * Emits `order` whenever explicit ordering is requested or numeric keys would otherwise
 * be reordered by JavaScript/JSON object property iteration.
 */
export function serializeManifestForJson(manifest, { fileOrder = null, includeOrder = false } = {}) {
  const out = { format: 3, kind: manifest.kind || "session" };
  if (manifest.id) out.id = manifest.id;
  if (manifest.name) out.name = clone(manifest.name);
  if (manifest.meta && Object.keys(manifest.meta).length) out.meta = clone(manifest.meta);
  if (Array.isArray(manifest.entries) && manifest.entries.length) out.entries = manifest.entries.slice();
  if (Array.isArray(manifest.leaves) && manifest.leaves.length) out.leaves = manifest.leaves.slice();
  if (Array.isArray(manifest.pool) && manifest.pool.length) out.pool = manifest.pool.slice();
  if (Array.isArray(manifest.paths) && manifest.paths.length) out.paths = manifest.paths.map(pathEntryToJson);
  const redirects = redirectTableToJson(manifest.redirects);
  if (redirects) out.redirects = redirects;

  const rawFiles = manifest.files || {};
  const existingKeys = Object.keys(rawFiles);
  const orderedKeys = Array.isArray(fileOrder) && fileOrder.length
    ? [...fileOrder.filter((k) => Object.hasOwn(rawFiles, k)), ...existingKeys.filter((k) => !fileOrder.includes(k))]
    : existingKeys;

  const filesObj = {};
  for (const key of orderedKeys) {
    filesObj[key] = fileEntryToJson(rawFiles[key], key);
  }
  out.files = filesObj;

  // JS moves integer-index keys to the front of object iteration, so persist explicit `order`
  // whenever numeric keys are present or the user explicitly reordered files.
  const actualKeyOrder = Object.keys(filesObj);
  const differsFromJsOrder = orderedKeys.some((k, i) => actualKeyOrder[i] !== k);
  if (includeOrder || differsFromJsOrder || (Array.isArray(manifest.order) && manifest.order.length) || hasNumericFileKeys(orderedKeys)) {
    if (orderedKeys.length) out.order = orderedKeys.slice();
  }

  const cfg = manifest.config || {};
  const outCfg = {};
  if (cfg.file) outCfg.file = cfg.file;
  if (cfg.level) outCfg.level = cfg.level;
  if (typeof cfg.auto_include === "boolean") outCfg.autoInclude = cfg.auto_include;
  if (typeof cfg.include_std === "boolean") outCfg.includeStd = cfg.include_std;
  if (cfg.display && Object.keys(cfg.display).length) outCfg.display = clone(cfg.display);
  if (Object.keys(outCfg).length) out.config = outCfg;

  return out;
}

/** Empty canonical session manifest (L1). */
export function emptySessionManifest() {
  return {
    format: 3,
    kind: "session",
    meta: {},
    entries: [],
    leaves: [],
    pool: [],
    paths: [],
    redirects: { include: {}, package: {}, subckt: {} },
    files: {},
    order: [],
    config: { display: {}, display_ignored: [] },
    trust: "local-user",
    compat: { mode: "native-format3" },
  };
}

/** Extract ordered initial file list from a Rust `Manifest`. */
function initialFileOrder(manifest) {
  const keys = Object.keys(manifest?.files || {});
  if (!Array.isArray(manifest?.order) || !manifest.order.length) return keys;
  const seen = new Set();
  const out = [];
  for (const k of manifest.order) {
    if (Object.hasOwn(manifest.files, k) && !seen.has(k)) {
      seen.add(k);
      out.push(k);
    }
  }
  for (const k of keys) {
    if (!seen.has(k)) {
      seen.add(k);
      out.push(k);
    }
  }
  return out;
}

/** Ensure a RedirectTable has `include`, `package`, `subckt` object maps. */
function ensureRedirectTable(table) {
  return {
    include: { ...(table?.include || {}) },
    package: { ...(table?.package || {}) },
    subckt: { ...(table?.subckt || {}) },
  };
}

/** Slugify an arbitrary manifest id/name into a safe prefix segment. */
function safePrefixBase(mount) {
  const raw = mount?.manifest?.id || mount?.name?.replace(/\.json$/i, "") || mount?.mountId || "lib";
  const slug = String(raw).trim().replace(/[^A-Za-z0-9._-]+/g, "-").replace(/^[.-]+|[.-]+$/g, "");
  return slug || mount?.mountId || "lib";
}

/**
 * Remap a single `IncludeRule` through `remapPath`.
 */
function remapIncludeRule(rule, remapPath) {
  if (!rule) return rule;
  if (rule.kind === "direct") {
    return { ...rule, to: remapPath(rule.to) };
  }
  if (rule.kind === "sections") {
    const sections = {};
    for (const [sec, target] of Object.entries(rule.sections || {})) {
      sections[sec] = { ...target, to: remapPath(target.to) };
    }
    return { kind: "sections", sections };
  }
  return clone(rule);
}

/** Remap a single `PackageRule` through `remapPath`. */
function remapPackageRule(rule, remapPath) {
  if (!rule) return rule;
  if (rule.kind === "direct") return { kind: "direct", to: remapPath(rule.to) };
  if (rule.kind === "versions") {
    const versions = {};
    for (const [ver, to] of Object.entries(rule.versions || {})) versions[ver] = remapPath(to);
    return { kind: "versions", versions };
  }
  return clone(rule);
}

/** Remap a single `SubcktRule` through `remapPath`. */
function remapSubcktRule(rule, remapPath) {
  if (!rule) return rule;
  const remapTarget = (t) => ({
    ...t,
    to: remapPath(t.to),
    ...(t.symbol ? { symbol: remapPath(t.symbol) } : {}),
  });
  if (rule.kind === "single") return { kind: "single", ...remapTarget(rule) };
  if (rule.kind === "multi") {
    return { kind: "multi", candidates: (rule.candidates || []).map(remapTarget) };
  }
  return clone(rule);
}

/** Remap an entire `RedirectTable` through `remapPath`. */
function remapRedirectTable(table, remapPath) {
  if (!table) return { include: {}, package: {}, subckt: {} };
  const include = {};
  for (const [k, v] of Object.entries(table.include || {})) include[k] = remapIncludeRule(v, remapPath);
  const pkg = {};
  for (const [k, v] of Object.entries(table.package || {})) pkg[k] = remapPackageRule(v, remapPath);
  const subckt = {};
  for (const [k, v] of Object.entries(table.subckt || {})) subckt[k] = remapSubcktRule(v, remapPath);
  return { include, package: pkg, subckt };
}

/** Remap a `PathEntry` when it matches a logical directory inside the remapped mount. */
function remapPathEntry(entry, dirPrefixMap, mountLogicalDirs) {
  const norm = normalizeLogicalPath(entry.path);
  // Anchored local disk directories stay anchored to disk; logical in-mount dirs follow their prefix.
  if (mountLogicalDirs.has(norm) && dirPrefixMap.has(norm)) {
    const nextDir = dirPrefixMap.get(norm);
    return { ...clone(entry), path: nextDir };
  }
  return clone(entry);
}

/** Create an isolated mount store (also used by Node unit tests). */
export function createMountStore() {
  let nextMountSeq = 1;
  const listeners = new Set();

  const session = {
    mountId: SESSION_MOUNT_ID,
    manifest: emptySessionManifest(),
    origin: "local",
    base: "",
    name: "Session",
    workspaceRoot: "/session",
    readers: new Map(), // logicalPath -> () => Promise<string | Uint8Array>
    sourceFor: null,
    fetchRemote: null,
    fileOrder: [],
    orderMode: "manifest",
    revision: 0,
  };

  /** @type {Map<string, object>} */
  const libraries = new Map();
  /** @type {string[]} */
  let libraryOrder = [];
  /** @type {Map<string, Map<string, { include: object, package: object, subckt: object }>>} */
  const overrides = new Map();

  function notify() {
    for (const fn of listeners) {
      try { fn(); } catch (e) { console.error(e); }
    }
  }

  function ensureOverrideEntry(mountId, logicalPath) {
    const lp = normalizeLogicalPath(logicalPath);
    let byFile = overrides.get(mountId);
    if (!byFile) {
      byFile = new Map();
      overrides.set(mountId, byFile);
    }
    let table = byFile.get(lp);
    if (!table) {
      table = { include: {}, package: {}, subckt: {} };
      byFile.set(lp, table);
    }
    return table;
  }

  function pruneEmptyOverride(mountId, logicalPath) {
    const lp = normalizeLogicalPath(logicalPath);
    const byFile = overrides.get(mountId);
    const table = byFile?.get(lp);
    if (!table) return;
    if (countTableRules(table) === 0) byFile.delete(lp);
    if (byFile.size === 0) overrides.delete(mountId);
  }

  function getMount(mountId) {
    if (mountId === SESSION_MOUNT_ID) return session;
    return libraries.get(mountId) ?? null;
  }

  /**
   * Mount a Rust-validated Format 3 (or adapted F1/F2) library in L2 with its own
   * runtime-allocated `mountId` (`mount-1`, `mount-2`, ...).
   */
  function mountLibrary({
    manifest,
    rawJson = null,
    origin = "local",
    base = "",
    name = "",
    workspaceRoot = null,
    readers = null,
    sourceFor = null,
    fetchRemote = null,
  }) {
    if (!manifest || typeof manifest !== "object") throw new Error("mountLibrary requires a parsed manifest.");
    const mountId = `mount-${nextMountSeq++}`;
    const cloned = clone(manifest);
    const mount = {
      mountId,
      manifest: cloned,
      rawJson: rawJson ?? `${JSON.stringify(serializeManifestForJson(cloned), null, 2)}\n`,
      origin,
      base: base ?? "",
      name: name || cloned.id || mountId,
      workspaceRoot: workspaceRoot || `/${mountId}`,
      readers: readers instanceof Map ? new Map(readers) : new Map(),
      sourceFor: sourceFor ?? null,
      fetchRemote: fetchRemote ?? null,
      activeEntry: cloned.entries?.[0] ?? Object.keys(cloned.files || {})[0] ?? null,
      configState: { displayPrompted: false, displayAppliedKeys: null },
      fileOrder: initialFileOrder(cloned),
      orderMode: "manifest",
      revision: 1,
    };
    libraries.set(mountId, mount);
    libraryOrder.push(mountId);
    notify();
    return mount;
  }

  /** Unmount an L2 library and automatically clear all session overrides for that `mountId`. */
  function unmountLibrary(mountId) {
    if (!libraries.has(mountId)) return false;
    libraries.delete(mountId);
    libraryOrder = libraryOrder.filter((id) => id !== mountId);
    overrides.delete(mountId);
    notify();
    return true;
  }

  /** Merge a `kind: "session"` manifest directly into L1 Session without changing per-file trust. */
  function mergeIntoSession({
    manifest,
    readers = null,
    sourceFor = null,
    fetchRemote = null,
  }) {
    if (!manifest || typeof manifest !== "object") throw new Error("mergeIntoSession requires a parsed manifest.");
    const incoming = clone(manifest);
    const s = session.manifest;

    for (const [lp, entry] of Object.entries(incoming.files || {})) {
      const norm = normalizeLogicalPath(lp);
      // Preserve immutable trust & anchored_source from the incoming Rust-validated manifest.
      s.files[norm] = clone(entry);
      if (!session.fileOrder.includes(norm)) session.fileOrder.push(norm);
      if (readers?.has(lp)) session.readers.set(norm, readers.get(lp));
      else if (readers?.has(norm)) session.readers.set(norm, readers.get(norm));
    }
    for (const entryPath of incoming.entries || []) {
      const norm = normalizeLogicalPath(entryPath);
      if (!s.entries.includes(norm)) s.entries.push(norm);
    }
    for (const leaf of incoming.leaves || []) {
      if (!s.leaves.includes(leaf)) s.leaves.push(leaf);
    }
    for (const poolPath of incoming.pool || []) {
      const norm = normalizeLogicalPath(poolPath);
      if (!s.pool.includes(norm)) s.pool.push(norm);
    }
    const existingPathKeys = new Set(s.paths.map((p) => JSON.stringify([p.anchored || p.path, !!p.subfolders, p.for, p.trust])));
    for (const p of incoming.paths || []) {
      const k = JSON.stringify([p.anchored || p.path, !!p.subfolders, p.for, p.trust]);
      if (!existingPathKeys.has(k)) {
        existingPathKeys.add(k);
        s.paths.push(clone(p));
      }
    }
    s.redirects = ensureRedirectTable(s.redirects);
    Object.assign(s.redirects.include, clone(incoming.redirects?.include || {}));
    Object.assign(s.redirects.package, clone(incoming.redirects?.package || {}));
    Object.assign(s.redirects.subckt, clone(incoming.redirects?.subckt || {}));
    if (sourceFor && !session.sourceFor) session.sourceFor = sourceFor;
    if (fetchRemote && !session.fetchRemote) session.fetchRemote = fetchRemote;
    s.order = session.fileOrder.slice();
    session.revision += 1;
    notify();
    return session;
  }

  /** Atomically replace a mounted library's manifest (used by View / Edit Manifest JSON). */
  function replaceLibraryManifest(mountId, nextManifest, rawJson = null) {
    const mount = libraries.get(mountId);
    if (!mount) throw new Error(`Unknown mountId: ${mountId}`);
    const cloned = clone(nextManifest);
    const oldOrder = mount.fileOrder;
    const nextKeys = Object.keys(cloned.files || {});
    mount.manifest = cloned;
    mount.rawJson = rawJson ?? `${JSON.stringify(serializeManifestForJson(cloned), null, 2)}\n`;
    mount.fileOrder = Array.isArray(cloned.order) && cloned.order.length
      ? initialFileOrder(cloned)
      : [...oldOrder.filter((k) => Object.hasOwn(cloned.files || {}, k)), ...nextKeys.filter((k) => !oldOrder.includes(k))];
    if (!mount.activeEntry || !Object.hasOwn(cloned.files || {}, mount.activeEntry)) {
      mount.activeEntry = cloned.entries?.[0] ?? nextKeys[0] ?? null;
    }
    // Prune overrides that targeted logical paths removed by the edited manifest.
    const byFile = overrides.get(mountId);
    if (byFile) {
      for (const lp of [...byFile.keys()]) {
        if (!Object.hasOwn(cloned.files || {}, lp)) byFile.delete(lp);
      }
      if (byFile.size === 0) overrides.delete(mountId);
    }
    mount.revision += 1;
    notify();
    return mount;
  }

  /** Visual-only reorder of L2 mounted library headers (never alters resolution or isolation). */
  function reorderLibraries(fromIndex, toIndex) {
    if (fromIndex === toIndex || fromIndex < 0 || toIndex < 0 || fromIndex >= libraryOrder.length || toIndex >= libraryOrder.length) {
      return false;
    }
    const [moved] = libraryOrder.splice(fromIndex, 1);
    libraryOrder.splice(toIndex, 0, moved);
    notify();
    return true;
  }

  /** Keyboard nudge for an L2 mounted library header (`delta`: `-1` up, `+1` down). */
  function moveLibrary(mountId, delta) {
    const index = libraryOrder.indexOf(mountId);
    if (index < 0) return false;
    return reorderLibraries(index, index + delta);
  }

  /** Get ordered logical file paths for a mount (`"session"` or L2 `mountId`). */
  function getOrderedFiles(mountId) {
    const mount = getMount(mountId);
    if (!mount) return [];
    const keys = Object.keys(mount.manifest?.files || {});
    const seen = new Set();
    const out = [];
    for (const k of mount.fileOrder || []) {
      if (Object.hasOwn(mount.manifest.files, k) && !seen.has(k)) {
        seen.add(k);
        out.push(k);
      }
    }
    for (const k of keys) {
      if (!seen.has(k)) {
        seen.add(k);
        out.push(k);
      }
    }
    return out;
  }

  /** Visual-only reorder of files within a group (never alters resolution or `effectiveRulesVersion`). */
  function reorderFiles(mountId, fromIndex, toIndex) {
    const mount = getMount(mountId);
    if (!mount) return false;
    const list = getOrderedFiles(mountId);
    if (fromIndex === toIndex || fromIndex < 0 || toIndex < 0 || fromIndex >= list.length || toIndex >= list.length) {
      return false;
    }
    const [moved] = list.splice(fromIndex, 1);
    list.splice(toIndex, 0, moved);
    mount.fileOrder = list;
    mount.orderMode = "custom";
    notify();
    return true;
  }

  /** Keyboard nudge for a file within its group (`delta`: `-1` up, `+1` down). */
  function moveFile(mountId, logicalPath, delta) {
    const list = getOrderedFiles(mountId);
    const index = list.indexOf(normalizeLogicalPath(logicalPath));
    if (index < 0) return false;
    return reorderFiles(mountId, index, index + delta);
  }

  /** Reset visual file ordering in a group: `"name"`, `"path"`, or `"manifest"`. */
  function resetFileOrder(mountId, mode = "manifest") {
    const mount = getMount(mountId);
    if (!mount) return [];
    const keys = Object.keys(mount.manifest?.files || {});
    let next;
    if (mode === "name") {
      next = keys.slice().sort((a, b) => pathBasename(a).localeCompare(pathBasename(b)) || a.localeCompare(b));
    } else if (mode === "path") {
      next = keys.slice().sort((a, b) => a.localeCompare(b));
    } else {
      next = initialFileOrder(mount.manifest);
    }
    mount.fileOrder = next;
    mount.orderMode = mode;
    notify();
    return next;
  }

  /** Set a per-`(mountId, logicalPath)` include redirect override (does not mutate the manifest). */
  function setIncludeOverride(mountId, logicalPath, matchKey, targetLogicalPath, section = undefined) {
    const mount = getMount(mountId);
    if (!mount) throw new Error(`Unknown mountId: ${mountId}`);
    const key = normalizeIncludeKey(matchKey);
    if (!key) throw new Error("Include match key cannot be empty.");
    const target = normalizeLogicalPath(targetLogicalPath);
    const table = ensureOverrideEntry(mountId, logicalPath);
    table.include[key] = section === undefined
      ? { kind: "direct", to: target }
      : { kind: "direct", to: target, section };
    mount.revision += 1;
    notify();
  }

  /** Clear a per-`(mountId, logicalPath)` include redirect override. */
  function clearIncludeOverride(mountId, logicalPath, matchKey) {
    const mount = getMount(mountId);
    if (!mount) return false;
    const key = normalizeIncludeKey(matchKey);
    const table = overrides.get(mountId)?.get(normalizeLogicalPath(logicalPath));
    if (!table || !Object.hasOwn(table.include, key)) return false;
    delete table.include[key];
    pruneEmptyOverride(mountId, logicalPath);
    mount.revision += 1;
    notify();
    return true;
  }

  /** Set a per-`(mountId, logicalPath)` package redirect override. */
  function setPackageOverride(mountId, logicalPath, pkgName, targetLogicalPath) {
    const mount = getMount(mountId);
    if (!mount) throw new Error(`Unknown mountId: ${mountId}`);
    const table = ensureOverrideEntry(mountId, logicalPath);
    table.package[pkgName] = { kind: "direct", to: normalizeLogicalPath(targetLogicalPath) };
    mount.revision += 1;
    notify();
  }

  /** Clear a per-`(mountId, logicalPath)` package redirect override. */
  function clearPackageOverride(mountId, logicalPath, pkgName) {
    const mount = getMount(mountId);
    if (!mount) return false;
    const table = overrides.get(mountId)?.get(normalizeLogicalPath(logicalPath));
    if (!table || !Object.hasOwn(table.package, pkgName)) return false;
    delete table.package[pkgName];
    pruneEmptyOverride(mountId, logicalPath);
    mount.revision += 1;
    notify();
    return true;
  }

  /**
   * Set a per-`(mountId, logicalPath)` subcircuit binding override (e.g. "Remember this choice").
   * When `allCandidates` has 2+ entries, promotes `chosenTarget` to index 0 while retaining all
   * other candidates so the user can still switch versions later.
   */
  function setSubcktOverride(mountId, logicalPath, master, chosenTarget, allCandidates = null) {
    const mount = getMount(mountId);
    if (!mount) throw new Error(`Unknown mountId: ${mountId}`);
    const table = ensureOverrideEntry(mountId, logicalPath);
    const normTarget = (t) => ({
      to: normalizeLogicalPath(t.to ?? t.logicalPath ?? t.entry),
      ...(t.definition ? { definition: t.definition } : {}),
      ...(t.symbol ? { symbol: normalizeLogicalPath(t.symbol) } : {}),
      ...(t.label ? { label: t.label } : {}),
    });
    const primary = normTarget(chosenTarget);
    if (Array.isArray(allCandidates) && allCandidates.length >= 2) {
      const normalized = allCandidates.map(normTarget);
      const rest = normalized.filter((c) => !(c.to === primary.to && (c.definition || "") === (primary.definition || "")));
      table.subckt[master] = { kind: "multi", candidates: [primary, ...rest] };
    } else {
      table.subckt[master] = { kind: "single", ...primary };
    }
    mount.revision += 1;
    notify();
  }

  /** Clear a per-`(mountId, logicalPath)` subcircuit override. */
  function clearSubcktOverride(mountId, logicalPath, master) {
    const mount = getMount(mountId);
    if (!mount) return false;
    const table = overrides.get(mountId)?.get(normalizeLogicalPath(logicalPath));
    if (!table || !Object.hasOwn(table.subckt, master)) return false;
    delete table.subckt[master];
    pruneEmptyOverride(mountId, logicalPath);
    mount.revision += 1;
    notify();
    return true;
  }

  function getFileOverrides(mountId, logicalPath) {
    return overrides.get(mountId)?.get(normalizeLogicalPath(logicalPath)) ?? null;
  }

  function getMountOverrides(mountId) {
    return overrides.get(mountId) ?? null;
  }

  function hasOverrides(mountId, logicalPath = null) {
    const byFile = overrides.get(mountId);
    if (!byFile || byFile.size === 0) return false;
    if (logicalPath === null) return true;
    return byFile.has(normalizeLogicalPath(logicalPath));
  }

  /**
   * Compile a canonical `rnl-view` `BuildContext` for `(mountId, entryLogicalPath)`,
   * merging manifest rules with per-`(mountId, logicalPath)` session overrides while
   * enforcing immutable `TrustOrigin` isolation and deterministic `effectiveRulesVersion`.
   */
  async function compileBuildContext(mountId, entryLogicalPath, {
    loadedTexts = {},
    globalPaths = [],
    autoIncludeDefault = true,
    includeStdDefault = true,
    reloadEpoch = 0,
  } = {}) {
    const mount = getMount(mountId);
    if (!mount) throw new Error(`Unknown mountId: ${mountId}`);
    const manifest = mount.manifest;
    const normEntry = normalizeLogicalPath(entryLogicalPath);
    const entryMeta = manifest.files?.[normEntry];
    const trust = entryMeta?.trust ?? manifest.trust ?? "local-user";
    const remote = isRemoteTrust(trust);
    const allowEnv = allowsGlobalEnvFallback(trust);
    const toWs = (lp) => workspacePathOf(mount, lp);
    const wsEntry = toWs(normEntry);

    const files = {};
    for (const [lp, text] of Object.entries(loadedTexts || {})) {
      if (typeof text !== "string") continue;
      const ws = lp.startsWith("/") ? lp : toWs(lp);
      files[ws] = text;
    }
    // Inline text entries from the manifest are always available in `files`.
    for (const [lp, entry] of Object.entries(manifest.files || {})) {
      if (entry?.source?.kind === "text" && typeof entry.source.text === "string") {
        const ws = toWs(lp);
        if (files[ws] === undefined) files[ws] = entry.source.text;
      }
    }

    const pool = (manifest.pool || []).map(toWs);
    const base_dirs = {};
    const file_paths = {};
    const catalog = {};
    const formats = {};
    const registered_packages = [];

    const toReqPath = (p) => {
      const usages = Array.isArray(p.for) && p.for.length ? p.for.slice() : ["include", "package", "autoInclude"];
      // Never leak a local disk directory path into a restricted/remote build.
      const pathStr = !allowsLocalDisk(trust)
        ? toWs(p.path || "")
        : (p.anchored && p.anchored.startsWith("/") ? p.anchored : toWs(p.path || ""));
      return { path: pathStr, subfolders: !!p.subfolders, for: usages };
    };

    const scope_paths = [];
    for (const p of manifest.paths || []) {
      if (!allowsLocalDisk(trust) && !allowsLocalDisk(p.trust ?? trust) && (p.path?.startsWith("..") || p.path?.startsWith("/"))) {
        continue;
      }
      scope_paths.push(toReqPath(p));
    }
    if (allowEnv && Array.isArray(globalPaths) && globalPaths.length) {
      for (const gp of globalPaths) {
        if (typeof gp === "string") scope_paths.push({ path: gp, subfolders: false, for: ["include", "package", "autoInclude"] });
        else if (gp?.dir) scope_paths.push({ path: gp.dir, subfolders: !!gp.subfolders, for: ["include", "package", "autoInclude"] });
      }
    }

    for (const [lp, entry] of Object.entries(manifest.files || {})) {
      const ws = toWs(lp);
      if (entry.base_dir) {
        base_dirs[ws] = !allowsLocalDisk(trust) ? toWs(entry.base_dir) : (entry.base_dir.startsWith("/") ? entry.base_dir : toWs(entry.base_dir));
      }
      if (Array.isArray(entry.paths) && entry.paths.length) {
        file_paths[ws] = entry.paths.map(toReqPath);
      }
      if (Array.isArray(entry.definitions)) {
        catalog[ws] = entry.definitions.slice();
      }
      if (entry.format) {
        formats[ws] = entry.format;
      }
    }

    // Build include_redirects & package_redirects: scope ("") + per-file + session overrides (highest priority).
    const include_redirects = {};
    const package_redirects = {};
    const mapIncRule = (rule) => remapIncludeRule(rule, toWs);
    const mapPkgRule = (rule) => remapPackageRule(rule, toWs);

    if (manifest.redirects?.include && Object.keys(manifest.redirects.include).length) {
      include_redirects[""] = Object.fromEntries(
        Object.entries(manifest.redirects.include).map(([k, v]) => [normalizeIncludeKey(k), mapIncRule(v)]),
      );
    }
    if (manifest.redirects?.package && Object.keys(manifest.redirects.package).length) {
      package_redirects[""] = Object.fromEntries(
        Object.entries(manifest.redirects.package).map(([k, v]) => [k, mapPkgRule(v)]),
      );
    }

    for (const [lp, entry] of Object.entries(manifest.files || {})) {
      const ws = toWs(lp);
      if (entry.redirects?.include && Object.keys(entry.redirects.include).length) {
        include_redirects[ws] = Object.fromEntries(
          Object.entries(entry.redirects.include).map(([k, v]) => [normalizeIncludeKey(k), mapIncRule(v)]),
        );
      }
      if (entry.redirects?.package && Object.keys(entry.redirects.package).length) {
        package_redirects[ws] = Object.fromEntries(
          Object.entries(entry.redirects.package).map(([k, v]) => [k, mapPkgRule(v)]),
        );
      }
    }

    // Apply per-(mountId, logicalPath) session overrides on top without mutating manifest.
    const mountOverrides = overrides.get(mountId);
    if (mountOverrides) {
      for (const [lp, table] of mountOverrides.entries()) {
        const ws = toWs(lp);
        if (table.include && Object.keys(table.include).length) {
          include_redirects[ws] = {
            ...(include_redirects[ws] || {}),
            ...Object.fromEntries(Object.entries(table.include).map(([k, v]) => [normalizeIncludeKey(k), mapIncRule(v)])),
          };
        }
        if (table.package && Object.keys(table.package).length) {
          package_redirects[ws] = {
            ...(package_redirects[ws] || {}),
            ...Object.fromEntries(Object.entries(table.package).map(([k, v]) => [k, mapPkgRule(v)])),
          };
        }
      }
    }

    // Build `bindings` from per-file overrides -> per-file redirects.subckt -> scope redirects.subckt -> Format 2 compat units.
    const bindings = [];
    const seenBindingKeys = new Set();
    const resolveDefinition = (target, master) => {
      if (target.definition) return target.definition;
      const targetMeta = manifest.files?.[normalizeLogicalPath(target.to)];
      if (Array.isArray(targetMeta?.definitions) && targetMeta.definitions.length === 1) {
        return targetMeta.definitions[0];
      }
      return master;
    };
    const resolveSymbol = (target) => {
      if (target.symbol) return toWs(target.symbol);
      const targetMeta = manifest.files?.[normalizeLogicalPath(target.to)];
      return targetMeta?.symbol ? toWs(targetMeta.symbol) : undefined;
    };
    const pushSubcktRule = (fromWs, master, rule) => {
      const dedup = `${fromWs || ""}\0${master.toLowerCase()}`;
      if (seenBindingKeys.has(dedup)) return;
      seenBindingKeys.add(dedup);
      const targets = rule.kind === "multi" ? (rule.candidates || []) : [rule];
      if (!targets.length) return;
      const primary = targets[0];
      const binding = {
        name: master,
        ...(fromWs ? { from: fromWs } : {}),
        entry: toWs(primary.to),
        definition: resolveDefinition(primary, master),
        ...(resolveSymbol(primary) ? { symbol: resolveSymbol(primary) } : {}),
        ...(primary.label ? { label: primary.label } : {}),
      };
      if (targets.length >= 2) {
        binding.candidates = targets.map((c) => ({
          entry: toWs(c.to),
          definition: resolveDefinition(c, master),
          ...(resolveSymbol(c) ? { symbol: resolveSymbol(c) } : {}),
          ...(c.label ? { label: c.label } : {}),
        }));
      }
      bindings.push(binding);
    };

    if (mountOverrides) {
      for (const [lp, table] of mountOverrides.entries()) {
        const ws = toWs(lp);
        for (const [master, rule] of Object.entries(table.subckt || {})) {
          pushSubcktRule(ws, master, rule);
        }
      }
    }
    for (const [lp, entry] of Object.entries(manifest.files || {})) {
      const ws = toWs(lp);
      for (const [master, rule] of Object.entries(entry.redirects?.subckt || {})) {
        pushSubcktRule(ws, master, rule);
      }
    }
    for (const [master, rule] of Object.entries(manifest.redirects?.subckt || {})) {
      pushSubcktRule(null, master, rule);
    }
    // Format 2 unit-scoped bindings (document-wide for that unit).
    if (manifest.compat?.mode === "format2" && entryMeta?.origin_unit_id) {
      const unitCtx = manifest.compat.units?.[entryMeta.origin_unit_id];
      for (const use of unitCtx?.uses || []) {
        pushSubcktRule(null, use.name, {
          kind: "single",
          to: use.target_logical_path,
          definition: use.definition,
          symbol: use.symbol,
        });
      }
    }

    const auto_include = typeof manifest.config?.auto_include === "boolean"
      ? manifest.config.auto_include
      : autoIncludeDefault;
    const include_std = typeof manifest.config?.include_std === "boolean"
      ? manifest.config.include_std
      : includeStdDefault;

    const buildContext = {
      files,
      registered_packages,
      pool,
      package_dirs: [],
      search_paths: [],
      auto_include,
      library_prefix: "",
      ...(Object.keys(base_dirs).length ? { base_dirs } : {}),
      ...(Object.keys(file_paths).length ? { file_paths } : {}),
      ...(scope_paths.length ? { scope_paths } : {}),
      ...(Object.keys(include_redirects).length ? { include_redirects } : {}),
      ...(Object.keys(package_redirects).length ? { package_redirects } : {}),
      ...(Object.keys(catalog).length ? { catalog } : {}),
      ...(bindings.length ? { bindings } : {}),
      ...(manifest.leaves?.length ? { leaves: manifest.leaves.slice() } : {}),
    };

    const effectiveRulesInput = {
      trust,
      remote,
      pool,
      scope_paths,
      file_paths,
      base_dirs,
      include_redirects,
      package_redirects,
      bindings,
      leaves: manifest.leaves || [],
      formats,
      catalog,
      registered_packages,
      auto_include,
      include_std,
      reload_epoch: reloadEpoch,
    };
    const rulesVersion = await effectiveRulesVersion(effectiveRulesInput);

    return {
      mountId,
      logicalPath: normEntry,
      entry: wsEntry,
      trust,
      remote,
      allowEnv,
      includeStd: include_std,
      autoInclude: auto_include,
      formats,
      buildContext,
      effectiveRulesInput,
      rulesVersion,
    };
  }

  /** Clear all state (for tests). */
  function reset() {
    nextMountSeq = 1;
    session.manifest = emptySessionManifest();
    session.readers.clear();
    session.sourceFor = null;
    session.fetchRemote = null;
    session.fileOrder = [];
    session.orderMode = "manifest";
    session.revision = 0;
    libraries.clear();
    libraryOrder = [];
    overrides.clear();
    notify();
  }

  return {
    getSession: () => session,
    getMount,
    getLibraries: () => libraryOrder.map((id) => libraries.get(id)).filter(Boolean),
    getLibraryOrder: () => libraryOrder.slice(),
    mountLibrary,
    unmountLibrary,
    mergeIntoSession,
    replaceLibraryManifest,
    reorderLibraries,
    moveLibrary,
    getOrderedFiles,
    reorderFiles,
    moveFile,
    resetFileOrder,
    setIncludeOverride,
    clearIncludeOverride,
    setPackageOverride,
    clearPackageOverride,
    setSubcktOverride,
    clearSubcktOverride,
    getFileOverrides,
    getMountOverrides,
    hasOverrides,
    compileBuildContext,
    subscribe(fn) {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    reset,
    // Internal accessors for transactional Dissolve helper below.
    _internal: { session, libraries, getLibraryOrderRef: () => libraryOrder, setLibraryOrder: (next) => { libraryOrder = next; }, overrides, notify },
  };
}

/**
 * Step 1 & 2 dry-run planner for transactional Dissolve into Session (spec §6.2).
 * Does not mutate any store state.
 */
export function planDissolve(store, mountId, {
  conflictStrategy = "prefix", // "prefix" | "overwrite"
  unsavedPhysicalKeys = new Set(),
  unsavedLogicalPaths = new Set(),
  existingSessionPaths = null,
} = {}) {
  const mount = store.getMount(mountId);
  if (!mount || mountId === SESSION_MOUNT_ID) {
    return { ok: false, blocked: true, reason: "not-found", message: `Library ${mountId} is not mounted.` };
  }
  const session = store.getSession();
  const sessionFiles = session.manifest.files || {};
  const occupied = new Set(Object.keys(sessionFiles));
  if (existingSessionPaths) {
    for (const p of existingSessionPaths) occupied.add(normalizeLogicalPath(p));
  }

  const unsavedPhys = unsavedPhysicalKeys instanceof Set ? unsavedPhysicalKeys : new Set(unsavedPhysicalKeys || []);
  const unsavedLog = new Set([...(unsavedLogicalPaths || [])].map(normalizeLogicalPath));

  const mountFiles = Object.entries(mount.manifest.files || {});
  const prefixBase = safePrefixBase(mount);

  // Pick a collision-free prefix (`<id>`, `<id>_2`, `<id>_3`, ...) for any colliding logical path.
  const findPrefix = () => {
    let suffix = 1;
    for (;;) {
      const candidate = suffix === 1 ? prefixBase : `${prefixBase}_${suffix}`;
      const conflict = mountFiles.some(([lp]) => occupied.has(lp) && occupied.has(`${candidate}/${lp}`));
      if (!conflict) return candidate;
      suffix += 1;
    }
  };
  const prefix = findPrefix();

  const pathMap = new Map();
  const collisions = [];
  const unsavedConflicts = [];
  const allocated = new Set();

  for (const [rawLp, entry] of mountFiles) {
    const lp = normalizeLogicalPath(rawLp);
    const hasCollision = occupied.has(lp);
    if (!hasCollision) {
      pathMap.set(lp, lp);
      allocated.add(lp);
      continue;
    }
    const existingEntry = sessionFiles[lp];
    const existingPhys = existingEntry ? physicalKeyOf(existingEntry, lp) : `logical:${lp}`;
    const targetPrefixPath = `${prefix}/${lp}`;
    let finalTarget = conflictStrategy === "overwrite" ? lp : targetPrefixPath;
    if (conflictStrategy !== "overwrite") {
      // Guard against an edge case where `<prefix>/<lp>` collides with another file in the same mount.
      let bump = 2;
      while (occupied.has(finalTarget) || allocated.has(finalTarget)) {
        finalTarget = `${prefixBase}_${bump}/${lp}`;
        bump += 1;
      }
    }
    const existingHasUnsaved = unsavedPhys.has(existingPhys) || unsavedLog.has(lp);
    collisions.push({
      logicalPath: lp,
      targetPath: finalTarget,
      prefixedPath: targetPrefixPath,
      existingTrust: existingEntry?.trust ?? "local-user",
      incomingTrust: entry.trust ?? mount.manifest.trust ?? "local-user",
      existingHasUnsaved,
    });
    if (conflictStrategy === "overwrite" && existingHasUnsaved) {
      unsavedConflicts.push({ logicalPath: lp, physicalKey: existingPhys });
    }
    pathMap.set(lp, finalTarget);
    allocated.add(finalTarget);
  }

  // Step 1: refuse overwriting any target file with unsaved drafts.
  if (unsavedConflicts.length > 0) {
    return {
      ok: false,
      blocked: true,
      reason: "unsaved-drafts",
      unsavedConflicts,
      collisions,
      pathMap,
      prefix,
      message: `Cannot overwrite files with unsaved edits: ${unsavedConflicts.map((c) => c.logicalPath).join(", ")}.`,
    };
  }

  const display = mount.manifest.config?.display || {};
  const hasUnappliedDisplay = !mount.configState?.displayPrompted && Object.keys(display).length > 0;

  return {
    ok: true,
    blocked: false,
    reason: null,
    unsavedConflicts: [],
    collisions,
    pathMap,
    prefix,
    hasUnappliedDisplay,
    display: hasUnappliedDisplay ? clone(display) : {},
    displayIgnored: mount.manifest.config?.display_ignored?.slice() || [],
  };
}

/**
 * Execute transactional 5-step Dissolve into Session (spec §6.2):
 *   1. Pre-check unsaved draft conflicts (refuse overwrite if unsaved drafts exist).
 *   2. Compute logical path map (direct merge when free, `<id>/` prefix on collision unless overwrite confirmed).
 *   3. Full remap of files, entries, config.file, baseDir, redirects, symbol, paths, leaves, pool,
 *      Format 2 unit uses, companion comment ownership, and overrides[mountId], keeping physical `src`,
 *      `anchored_source`, immutable `TrustOrigin`, and netlist text completely untouched.
 *   4. Surface unapplied `config.display` for one-time apply then discard from session.
 *   5. Validate final merged session manifest via Rust `validateManifest` before atomic commit;
 *      roll back completely on any error.
 */
export async function executeDissolve(store, mountId, {
  conflictStrategy = "prefix",
  unsavedPhysicalKeys = new Set(),
  unsavedLogicalPaths = new Set(),
  existingSessionPaths = null,
  validateManifest = null,
  commentOwners = null, // optional Map<commentLogicalPath, ownerLogicalPath>
  activeFile = null,
  applyDisplay = false,
} = {}) {
  const plan = planDissolve(store, mountId, {
    conflictStrategy,
    unsavedPhysicalKeys,
    unsavedLogicalPaths,
    existingSessionPaths,
  });
  if (!plan.ok) return plan;

  const { session, libraries, getLibraryOrderRef, setLibraryOrder, overrides, notify } = store._internal;
  const mount = libraries.get(mountId);
  if (!mount) return { ok: false, blocked: true, reason: "not-found", message: `Library ${mountId} is not mounted.` };

  const pathMap = plan.pathMap;
  const remapPath = (p) => {
    const norm = normalizeLogicalPath(p);
    return pathMap.get(norm) ?? norm;
  };

  // Track which logical directories inside the mount moved together, for path remapping.
  const mountLogicalDirs = new Set();
  const dirPrefixMap = new Map();
  const unmovedDirs = new Set();
  for (const [oldLp, newLp] of pathMap.entries()) {
    const oldDir = logicalDirname(oldLp);
    const newDir = logicalDirname(newLp);
    mountLogicalDirs.add(oldDir);
    if (oldDir === newDir) unmovedDirs.add(oldDir);
    else if (!dirPrefixMap.has(oldDir)) dirPrefixMap.set(oldDir, newDir);
  }

  // Construct candidate merged session manifest (never mutating `session` until Step 5 succeeds).
  const candidateSession = clone(session.manifest);
  candidateSession.redirects = ensureRedirectTable(candidateSession.redirects);
  const candidateOrder = session.fileOrder.slice();
  const candidateReaders = new Map(session.readers);

  // Materialize Format 2 unit `uses` into per-file redirects.subckt so Format 2 libraries
  // remain completely functional after dissolving into L1 Session.
  const f2UnitRedirects = new Map();
  if (mount.manifest.compat?.mode === "format2") {
    for (const unitCtx of Object.values(mount.manifest.compat.units || {})) {
      const lp = normalizeLogicalPath(unitCtx.logical_path);
      if (!unitCtx.uses?.length) continue;
      const subcktMap = {};
      for (const use of unitCtx.uses) {
        subcktMap[use.name] = {
          kind: "single",
          to: remapPath(use.target_logical_path),
          definition: use.definition,
          ...(use.symbol ? { symbol: remapPath(use.symbol) } : {}),
        };
      }
      f2UnitRedirects.set(lp, subcktMap);
    }
  }

  // Step 3: remap files, preserving immutable `source`, `anchored_source`, and `trust`.
  const incomingTopRedirects = remapRedirectTable(mount.manifest.redirects, remapPath);
  const incomingTopPaths = (mount.manifest.paths || []).map((p) => remapPathEntry(p, dirPrefixMap, mountLogicalDirs));

  for (const [rawOldLp, rawEntry] of Object.entries(mount.manifest.files || {})) {
    const oldLp = normalizeLogicalPath(rawOldLp);
    const newLp = remapPath(oldLp);
    const entry = clone(rawEntry);
    // Security invariant: trust & physical source NEVER escalate or rewrite netlist text.
    entry.trust = rawEntry.trust ?? mount.manifest.trust ?? "local-user";
    entry.anchored_source = clone(rawEntry.anchored_source);
    // Preserve anchored HTTPS URL explicitly in `source` so mixed local+remote session
    // re-serialization never mistakes a remote relative `src` for a local disk path.
    entry.source = entry.anchored_source?.kind === "remote" && entry.anchored_source.url
      ? { kind: "src", value: entry.anchored_source.url }
      : clone(rawEntry.source);
    if (entry.symbol) entry.symbol = remapPath(entry.symbol);
    if (entry.base_dir) {
      const normBase = normalizeLogicalPath(entry.base_dir);
      if (dirPrefixMap.has(normBase)) entry.base_dir = dirPrefixMap.get(normBase);
    }
    entry.paths = (entry.paths || []).map((p) => remapPathEntry(p, dirPrefixMap, mountLogicalDirs));
    // If this file moved to a prefixed directory while some siblings stayed in `oldDir`,
    // preserve relative includes to those unmoved siblings without touching netlist text.
    const oldDir = logicalDirname(oldLp);
    const newDir = logicalDirname(newLp);
    if (oldDir !== newDir && unmovedDirs.has(oldDir)) {
      if (oldDir) {
        const hasOldDir = entry.paths.some((p) => normalizeLogicalPath(p.path) === oldDir);
        if (!hasOldDir) {
          entry.paths.push({
            path: oldDir,
            anchored: null,
            subfolders: false,
            for: ["include"],
            trust: entry.trust,
          });
        }
      } else {
        // Root-level unmoved siblings: bind explicit include redirects so relative includes
        // remain valid under both local and remote origins without emitting an empty `paths` string.
        entry.redirects = ensureRedirectTable(entry.redirects);
        for (const [sibOld, sibNew] of pathMap.entries()) {
          if (sibOld !== oldLp && logicalDirname(sibOld) === "" && sibOld === sibNew) {
            const key = normalizeIncludeKey(sibOld);
            if (!Object.hasOwn(entry.redirects.include, key)) {
              entry.redirects.include[key] = { kind: "direct", to: sibNew };
            }
          }
        }
      }
    }
    entry.redirects = remapRedirectTable(entry.redirects, remapPath);
    if (f2UnitRedirects.has(oldLp)) {
      entry.redirects.subckt = { ...f2UnitRedirects.get(oldLp), ...entry.redirects.subckt };
    }
    // Scope-level redirects from the dissolved library attach to its dissolved files so they
    // do not hijack unrelated pre-existing session files while preserving original semantics.
    if (countTableRules(incomingTopRedirects) > 0) {
      entry.redirects.include = { ...incomingTopRedirects.include, ...entry.redirects.include };
      entry.redirects.package = { ...incomingTopRedirects.package, ...entry.redirects.package };
      entry.redirects.subckt = { ...incomingTopRedirects.subckt, ...entry.redirects.subckt };
    }
    if (incomingTopPaths.length) {
      const seenP = new Set(entry.paths.map((p) => JSON.stringify([p.anchored || p.path, !!p.subfolders, p.for, p.trust])));
      for (const p of incomingTopPaths) {
        const k = JSON.stringify([p.anchored || p.path, !!p.subfolders, p.for, p.trust]);
        if (!seenP.has(k)) {
          seenP.add(k);
          entry.paths.push(clone(p));
        }
      }
    }
    candidateSession.files[newLp] = entry;
    if (!candidateOrder.includes(newLp)) candidateOrder.push(newLp);
    if (mount.readers?.has(oldLp)) candidateReaders.set(newLp, mount.readers.get(oldLp));
    else if (mount.readers?.has(rawOldLp)) candidateReaders.set(newLp, mount.readers.get(rawOldLp));
  }

  for (const ep of mount.manifest.entries || []) {
    const mapped = remapPath(ep);
    if (!candidateSession.entries.includes(mapped)) candidateSession.entries.push(mapped);
  }
  for (const pp of mount.manifest.pool || []) {
    const mapped = remapPath(pp);
    if (!candidateSession.pool.includes(mapped)) candidateSession.pool.push(mapped);
  }
  for (const leaf of mount.manifest.leaves || []) {
    if (!candidateSession.leaves.includes(leaf)) candidateSession.leaves.push(leaf);
  }
  if (mount.manifest.config?.file) {
    candidateSession.config = { ...(candidateSession.config || {}), file: remapPath(mount.manifest.config.file) };
  }
  // Step 4: `config.display` is never carried persistently into session config (discarded after one-time prompt).
  candidateSession.config = { ...(candidateSession.config || {}), display: {}, display_ignored: [] };
  candidateSession.order = candidateOrder.slice();

  // Remap per-file session overrides `overrides[mountId]` -> `overrides["session"]`.
  const remappedOverrides = new Map();
  const existingSessionOverrides = overrides.get(SESSION_MOUNT_ID);
  if (existingSessionOverrides) {
    for (const [k, v] of existingSessionOverrides.entries()) remappedOverrides.set(k, clone(v));
  }
  const sourceOverrides = overrides.get(mountId);
  if (sourceOverrides) {
    for (const [oldLp, table] of sourceOverrides.entries()) {
      const newLp = remapPath(oldLp);
      const mapped = remapRedirectTable(table, remapPath);
      const prev = remappedOverrides.get(newLp) || { include: {}, package: {}, subckt: {} };
      remappedOverrides.set(newLp, {
        include: { ...prev.include, ...mapped.include },
        package: { ...prev.package, ...mapped.package },
        subckt: { ...prev.subckt, ...mapped.subckt },
      });
    }
  }

  // Remap companion comment ownership if provided.
  const remappedCommentOwners = new Map();
  if (commentOwners instanceof Map) {
    for (const [commentLp, ownerLp] of commentOwners.entries()) {
      remappedCommentOwners.set(remapPath(commentLp), remapPath(ownerLp));
    }
  }

  // Step 5: Validate final merged session manifest via Rust engine before atomic commit.
  if (typeof validateManifest === "function") {
    const validationJson = serializeManifestForJson(candidateSession, {
      fileOrder: candidateOrder,
      includeOrder: candidateOrder.length > 0,
    });
    // Ensure every file in validation payload has a valid source for schema validation while
    // never escalating trust (trust is preserved verbatim from `candidateSession.files`).
    const allRemote = Object.values(candidateSession.files).every((f) => f.trust === "remote");
    const validationOrigin = allRemote && mount.origin === "remote" ? "remote" : "local";
    const validationBase = validationOrigin === "remote" ? mount.base : (session.base || mount.base || "/");
    try {
      await validateManifest({
        input: JSON.stringify(validationJson),
        origin: validationOrigin,
        base: validationBase,
      });
    } catch (error) {
      // Full rollback: zero mutation occurred on `store`.
      return {
        ok: false,
        blocked: true,
        reason: "validation-failed",
        error,
        message: error instanceof Error ? error.message : String(error),
      };
    }
  }

  // Atomic commit: update session, transfer overrides, unmount source library.
  session.manifest = candidateSession;
  session.fileOrder = candidateOrder;
  session.readers = candidateReaders;
  if (!session.sourceFor && mount.sourceFor) session.sourceFor = mount.sourceFor;
  if (!session.fetchRemote && mount.fetchRemote) session.fetchRemote = mount.fetchRemote;
  session.revision += 1;

  if (remappedOverrides.size > 0) overrides.set(SESSION_MOUNT_ID, remappedOverrides);
  else overrides.delete(SESSION_MOUNT_ID);
  overrides.delete(mountId);
  libraries.delete(mountId);
  setLibraryOrder(getLibraryOrderRef().filter((id) => id !== mountId));
  notify();

  const remappedActiveFile = activeFile ? remapPath(activeFile) : null;
  return {
    ok: true,
    blocked: false,
    pathMap,
    collisions: plan.collisions,
    remappedActiveFile,
    remappedCommentOwners,
    applyDisplayOnce: Boolean(applyDisplay && plan.hasUnappliedDisplay),
    display: plan.display,
    displayIgnored: plan.displayIgnored,
  };
}

/** Default singleton mount store used by the Viewer page. */
export const mountStore = createMountStore();

/**
 * Parse a SPICE `.subckt` or Spectre `subckt` header in `text` to extract declared port names
 * for non-blocking port-mismatch warnings in the multi-version subcircuit picker.
 */
export function extractSubcktPorts(text, definition) {
  if (typeof text !== "string" || !definition) return null;
  const target = definition.toLowerCase();
  const lines = text.split(/\r?\n/);
  for (let i = 0; i < lines.length; i++) {
    const raw = lines[i];
    const spice = /^\s*\.subckt\s+(\S+)(.*)$/i.exec(raw);
    if (spice && spice[1].toLowerCase() === target) {
      let rest = spice[2];
      while (i + 1 < lines.length && /^\s*\+/.test(lines[i + 1])) {
        i += 1;
        rest += " " + lines[i].replace(/^\s*\+/, "");
      }
      rest = rest.replace(/[;$].*$/, "");
      const tokens = rest.trim().split(/\s+/).filter(Boolean);
      const ports = [];
      for (const tok of tokens) {
        if (/^params?:$/i.test(tok) || tok.includes("=")) break;
        ports.push(tok);
      }
      return ports;
    }
    const spectre = /^\s*(?:inline\s+)?subckt\s+(\S+)(.*)$/i.exec(raw);
    if (spectre && spectre[1].toLowerCase() === target) {
      let rest = spectre[2];
      while (rest.trimEnd().endsWith("\\") && i + 1 < lines.length) {
        rest = rest.trimEnd().slice(0, -1) + " ";
        i += 1;
        rest += lines[i];
      }
      rest = rest.replace(/\/\/.*$/, "").replace(/[()]/g, " ");
      const tokens = rest.trim().split(/\s+/).filter(Boolean);
      const ports = [];
      for (const tok of tokens) {
        if (tok.includes("=")) break;
        ports.push(tok);
      }
      return ports;
    }
  }
  return null;
}

/** Whether two port lists differ in count or terminal names (case-insensitive for SPICE). */
export function portsDiffer(a, b) {
  if (!Array.isArray(a) || !Array.isArray(b)) return false;
  if (a.length !== b.length) return true;
  return a.some((p, i) => String(p).toLowerCase() !== String(b[i]).toLowerCase());
}
