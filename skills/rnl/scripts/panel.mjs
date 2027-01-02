#!/usr/bin/env node
// Zero-dependency helper for RNL Viewer ephemeral panel mode (?shell=panel).
// Discovers or installs a compatible Viewer (>= 0.6.6) with SHA-256 verification
// and forwards push/exec/pull while safely capturing Windows GUI-subsystem stdout.
// Licence: MIT (see ../LICENSE.md).

import { request as httpRequest } from "node:http";
import { setTimeout as delay } from "node:timers/promises";
import { parseArgs } from "node:util";
import { randomUUID, createHash } from "node:crypto";
import { spawn, spawnSync } from "node:child_process";
import {
  createReadStream,
  createWriteStream,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import os from "node:os";
import path from "node:path";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";
import { fileURLToPath } from "node:url";

export const MIN_VERSION = "0.6.6";
export const REPO = "rich-netlist/rnl";
export const DEFAULT_TAG = "viewer-v0.7.3";
export const NUMERIC_OR_ARRAY_KEYS = new Set([
  "zoom",
  "factor",
  "padding",
  "offset",
  "limit",
  "center",
  "bounds",
  "width",
  "height",
  "scale",
]);

const TAG_RE = /^viewer-v(\d+\.\d+\.\d+)$/;
const KEY_RE = /^[A-Za-z0-9_-]{8,128}$/;

export function parseSemver(input) {
  if (typeof input !== "string") return null;
  const line = input.split(/\r?\n/, 1)[0].trim();
  if (!line) return null;
  const cleaned = line.replace(/\bviewer-v/i, "v");
  const m = cleaned.match(/(?:^|[\s/:_-])v?(\d+)\.(\d+)\.(\d+)(?:\.\d+)?(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?(?=$|[\s),;])/);
  if (!m) return null;
  return {
    major: Number(m[1]),
    minor: Number(m[2]),
    patch: Number(m[3]),
    prerelease: m[4] || "",
    raw: m[4] ? `${m[1]}.${m[2]}.${m[3]}-${m[4]}` : `${m[1]}.${m[2]}.${m[3]}`,
  };
}

export function compareSemver(a, b) {
  const pa = typeof a === "string" ? parseSemver(a) : a;
  const pb = typeof b === "string" ? parseSemver(b) : b;
  if (!pa || !pb) throw new Error(`Invalid semver comparison: ${String(a)} vs ${String(b)}`);
  for (const k of ["major", "minor", "patch"]) {
    if (pa[k] !== pb[k]) return pa[k] - pb[k];
  }
  if (!pa.prerelease && !pb.prerelease) return 0;
  if (!pa.prerelease) return 1;
  if (!pb.prerelease) return -1;
  const sa = pa.prerelease.split(".");
  const sb = pb.prerelease.split(".");
  for (let i = 0; i < Math.max(sa.length, sb.length); i++) {
    if (i >= sa.length) return -1;
    if (i >= sb.length) return 1;
    if (sa[i] === sb[i]) continue;
    const na = /^\d+$/.test(sa[i]);
    const nb = /^\d+$/.test(sb[i]);
    if (na && nb) return Number(sa[i]) - Number(sb[i]);
    if (na !== nb) return na ? -1 : 1;
    return sa[i] < sb[i] ? -1 : 1;
  }
  return 0;
}

export function assetForPlatform(tag, platform = process.platform, arch = process.arch) {
  const m = TAG_RE.exec(tag);
  if (!m) throw new Error(`Invalid viewer tag ${JSON.stringify(tag)} (expected viewer-vX.Y.Z)`);
  const version = m[1];
  const base = `https://github.com/${REPO}/releases/download/${tag}`;
  const sha256Url = `${base}/SHA256SUMS.txt`;
  if (platform === "win32" && arch === "x64") {
    const asset = `RNL-Viewer-${version}-with-packages-windows-x64.zip`;
    return { supported: true, kind: "zip", tag, version, asset, url: `${base}/${asset}`, sha256Url };
  }
  if (platform === "linux" && arch === "x64") {
    const asset = `rnl-viewer-local-${version}-linux-x86_64-with-packages.tar.gz`;
    return { supported: true, kind: "tgz", tag, version, asset, url: `${base}/${asset}`, sha256Url };
  }
  if (platform === "darwin" && (arch === "arm64" || arch === "x64")) {
    const macArch = arch === "x64" ? "x86_64" : arch;
    const asset = `RNL-Viewer-${version}-with-packages-macos-${macArch}.dmg`;
    return {
      supported: false,
      reason: "manual-install-required",
      tag,
      version,
      asset,
      url: `${base}/${asset}`,
      sha256Url,
      hint: `Download ${asset} and SHA256SUMS.txt, verify SHA-256, copy RNL Viewer.app to /Applications, then run: xattr -dr com.apple.quarantine "/Applications/RNL Viewer.app"`,
    };
  }
  return {
    supported: false,
    reason: "unsupported-platform",
    tag,
    version,
    platform,
    arch,
    sha256Url,
    hint: `No automated portable download for ${platform}/${arch}; install RNL Viewer from https://github.com/${REPO}/releases/tag/${tag} or set RNL_VIEWER.`,
  };
}

export function parseSha256Sums(text, assetName) {
  const matches = [];
  for (const rawLine of String(text).split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith("#")) continue;
    const m = line.match(/^([0-9a-fA-F]{64})\s+\*?(.+)$/);
    if (!m) continue;
    const name = m[2].trim().replace(/^\.\//, "");
    if (name === assetName) matches.push(m[1].toLowerCase());
  }
  if (matches.length !== 1) {
    throw new Error(`Expected exactly 1 SHA-256 entry for ${assetName}, found ${matches.length}`);
  }
  return matches[0];
}

export function extractPortAndKey(raw) {
  const lines = String(raw || "")
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter(Boolean);
  for (const line of lines) {
    if (/^https?:\/\//i.test(line)) {
      if (!/^http:\/\/(?:127\.0\.0\.1|localhost):\d+(?:[/?#]|$)/i.test(line)) throw new Error("Expected http:// on loopback (127.0.0.1 or localhost)");
      let u;
      try {
        u = new URL(line);
      } catch {
        throw new Error("Invalid panel URL");
      }
      if (u.protocol !== "http:") throw new Error("Panel URL must use http:// on loopback");
      if (u.hostname !== "127.0.0.1" && u.hostname !== "localhost") {
        throw new Error("Panel URL host must be 127.0.0.1 or localhost");
      }
      const port = Number(u.port);
      if (!Number.isInteger(port) || port < 1 || port > 65535) {
        throw new Error("Panel URL is missing a valid port");
      }
      const hash = u.hash.startsWith("#") ? u.hash.slice(1) : u.hash;
      const key = new URLSearchParams(hash).get("k") || "";
      if (key && !KEY_RE.test(key)) throw new Error("Panel URL contains an invalid session key");
      return { port, key: key || null };
    }
    const pm = line.match(/^panel:\s+port=(\d+)\s+key=(\S+)$/);
    if (pm) {
      const port = Number(pm[1]);
      const key = pm[2];
      if (!Number.isInteger(port) || port < 1 || port > 65535) throw new Error("Invalid panel port");
      if (!KEY_RE.test(key)) throw new Error("Invalid panel session key");
      return { port, key };
    }
  }
  throw new Error("No panel URL or panel: header line found");
}

export function normalizeExecArgs(rawPairs) {
  const out = [];
  for (const item of rawPairs) {
    const flag = item.flag;
    const value = item.value;
    if (typeof value !== "string" || !value.includes("=")) {
      throw new Error(`${flag} expects KEY=VALUE`);
    }
    if (flag === "--json") {
      out.push("--json", value);
      continue;
    }
    const eq = value.indexOf("=");
    const key = value.slice(0, eq);
    const val = value.slice(eq + 1);
    if ((key === "withMarks" || key === "withContext") && (val === "true" || val === "false")) {
      out.push("--json", value);
      continue;
    }
    if (NUMERIC_OR_ARRAY_KEYS.has(key)) {
      try {
        const parsed = JSON.parse(val);
        const isJsonScalarOrCompound =
          parsed === null ||
          typeof parsed === "object" ||
          typeof parsed === "boolean" ||
          (typeof parsed === "number" && Number.isFinite(parsed));
        if (isJsonScalarOrCompound) {
          out.push("--json", value);
          continue;
        }
      } catch {
        // Leave malformed literals untouched so rnl-viewer reports its own error.
      }
    }
    out.push("--arg", value);
  }
  return out;
}

export function mergeNoProxy(env) {
  const next = { ...env };
  const existing = next.NO_PROXY || next.no_proxy || "";
  const items = existing
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);
  const lower = new Set(items.map((s) => s.toLowerCase()));
  if (!lower.has("*")) {
    for (const host of ["127.0.0.1", "localhost"]) {
      if (!lower.has(host)) {
        items.push(host);
        lower.add(host);
      }
    }
  }
  const joined = items.join(",");
  next.NO_PROXY = joined;
  next.no_proxy = joined;
  return next;
}

export function selectLatestViewerTag(releases) {
  let best = null;
  for (const r of releases || []) {
    if (!r || r.draft || r.prerelease) continue;
    const name = r.tag_name || r.tagName || "";
    const m = TAG_RE.exec(name);
    if (!m) continue;
    const sv = parseSemver(m[1]);
    if (!sv) continue;
    if (!best || compareSemver(sv, best.sv) > 0) best = { tag: name, sv };
  }
  return best ? best.tag : null;
}

function classifyBinary(exe) {
  const base = path.basename(exe).toLowerCase();
  if (base === "rnl-viewer-local" || base === "rnl-viewer-local.exe") {
    return { kind: "local", prefix: [] };
  }
  return { kind: "desktop", prefix: ["--serve"] };
}

function cacheRoot() {
  if (process.platform === "win32") {
    const base = process.env.LOCALAPPDATA || path.join(os.homedir(), "AppData", "Local");
    return path.join(base, "rnl", "cache");
  }
  const base = process.env.XDG_CACHE_HOME || path.join(os.homedir(), ".cache");
  return path.join(base, "rnl");
}

function isFile(p) {
  try {
    return Boolean(p) && statSync(p).isFile();
  } catch {
    return false;
  }
}

function findBinaryInDir(dir, platform = process.platform, depth = 0) {
  if (depth > 3 || !existsSync(dir)) return null;
  let entries;
  try {
    entries = readdirSync(dir, { withFileTypes: true });
  } catch {
    return null;
  }
  for (const e of entries) {
    if (!e.isFile()) continue;
    const name = e.name;
    const low = name.toLowerCase();
    if (platform === "win32" && (low === "rnl-viewer.exe" || low === "rnl-viewer-local.exe" || /^rnl-viewer-.*-windows-.*\.exe$/.test(low))) {
      return path.join(dir, name);
    }
    if (platform !== "win32" && (name === "rnl-viewer-local" || name === "rnl-viewer")) {
      return path.join(dir, name);
    }
  }
  for (const e of entries) {
    if (e.isDirectory()) {
      const hit = findBinaryInDir(path.join(dir, e.name), platform, depth + 1);
      if (hit) return hit;
    }
  }
  return null;
}

function legacyWindowsPaths() {
  if (process.platform !== "win32") return new Set();
  const list = [];
  if (process.env.LOCALAPPDATA) list.push(path.join(process.env.LOCALAPPDATA, "RNL Viewer", "rnl-viewer.exe"));
  if (process.env.ProgramFiles) list.push(path.join(process.env.ProgramFiles, "RNL Viewer", "rnl-viewer.exe"));
  return new Set(list.map((p) => path.resolve(p).toLowerCase()));
}

function listCandidates() {
  const raw = [];
  const legacy = legacyWindowsPaths();
  if (process.env.RNL_VIEWER) raw.push({ exe: process.env.RNL_VIEWER, source: "env" });

  if (process.platform === "win32") {
    const local = process.env.LOCALAPPDATA || path.join(os.homedir(), "AppData", "Local");
    raw.push({ exe: path.join(local, "RNL Viewer", "bin", "rnl-viewer.exe"), source: "standard" });
    if (process.env.ProgramFiles) {
      raw.push({ exe: path.join(process.env.ProgramFiles, "RNL Viewer", "bin", "rnl-viewer.exe"), source: "standard" });
    }
  } else if (process.platform === "darwin") {
    raw.push({ exe: "/Applications/RNL Viewer.app/Contents/MacOS/rnl-viewer", source: "standard" });
    raw.push({ exe: path.join(os.homedir(), "Applications", "RNL Viewer.app", "Contents", "MacOS", "rnl-viewer"), source: "standard" });
  } else {
    for (const p of [
      "/usr/local/bin/rnl-viewer-local",
      "/usr/local/bin/rnl-viewer",
      "/usr/bin/rnl-viewer",
      path.join(os.homedir(), ".local", "bin", "rnl-viewer-local"),
      path.join(os.homedir(), ".local", "bin", "rnl-viewer"),
    ]) {
      raw.push({ exe: p, source: "standard" });
    }
  }

  const cache = cacheRoot();
  if (existsSync(cache)) {
    try {
      const dirs = readdirSync(cache, { withFileTypes: true })
        .filter((e) => e.isDirectory() && /^viewer-\d+\.\d+\.\d+$/.test(e.name))
        .map((e) => ({ name: e.name, sv: parseSemver(e.name.slice("viewer-".length)) }))
        .filter((x) => x.sv)
        .sort((a, b) => compareSemver(b.sv, a.sv));
      for (const d of dirs) {
        const hit = findBinaryInDir(path.join(cache, d.name));
        if (hit) raw.push({ exe: hit, source: "cache" });
      }
    } catch {
      // Ignore unreadable cache directory.
    }
  }

  const names = process.platform === "win32" ? ["rnl-viewer-local.exe", "rnl-viewer.exe"] : ["rnl-viewer-local", "rnl-viewer"];
  for (const dir of (process.env.PATH || "").split(path.delimiter).filter(Boolean)) {
    for (const name of names) raw.push({ exe: path.join(dir, name), source: "path" });
  }

  for (const lp of legacy) raw.push({ exe: lp, source: "legacy" });

  const seen = new Set();
  const dedup = [];
  for (const item of raw) {
    const resolved = path.resolve(item.exe);
    const key = process.platform === "win32" ? resolved.toLowerCase() : resolved;
    if (seen.has(key)) continue;
    seen.add(key);
    if (isFile(resolved)) dedup.push({ ...item, exe: resolved, legacy: legacy.has(key) });
  }
  return dedup;
}

function readWindowsVersion(exe) {
  const ps = spawnSync(
    "powershell.exe",
    [
      "-NoProfile",
      "-NonInteractive",
      "-Command",
      "$v = (Get-Item -LiteralPath $env:RNL_PROBE_EXE).VersionInfo; if ($v.ProductVersion) { $v.ProductVersion } else { $v.FileVersion }",
    ],
    {
      env: { ...process.env, RNL_PROBE_EXE: exe },
      stdio: ["ignore", "pipe", "pipe"],
      windowsHide: true,
      timeout: 5000,
      encoding: "utf8",
    },
  );
  if (ps.status !== 0) return null;
  return parseSemver(ps.stdout || "");
}

function probeBinary(item) {
  const { kind, prefix } = classifyBinary(item.exe);
  let sv = null;
  if (process.platform === "win32") {
    sv = readWindowsVersion(item.exe);
    if (sv) return { ...item, kind, prefix, version: sv.raw, sv };
    if (item.legacy) return { ...item, kind, prefix, version: null, sv: null, status: "legacy-unknown" };
  }
  const r = spawnSync(item.exe, [...prefix, "--version"], {
    stdio: ["ignore", "pipe", "pipe"],
    windowsHide: true,
    timeout: 5000,
    encoding: "utf8",
  });
  if (r.status === 0) {
    sv = parseSemver(r.stdout || r.stderr || "");
  }
  return { ...item, kind, prefix, version: sv ? sv.raw : null, sv };
}

function locateViewer() {
  const candidates = listCandidates();
  const found = [];
  let best = null;
  for (const c of candidates) {
    const info = probeBinary(c);
    const compatible = Boolean(info.sv && compareSemver(info.sv, MIN_VERSION) >= 0);
    found.push({
      exe: info.exe,
      kind: info.kind,
      source: info.source,
      version: info.version,
      compatible,
    });
    if (!compatible) continue;
    if (info.source === "env") {
      return { ok: true, exe: info.exe, kind: info.kind, version: info.version, prefix: info.prefix, source: info.source, found };
    }
    if (!best || compareSemver(info.sv, best.sv) > 0) best = info;
  }
  if (best) {
    return { ok: true, exe: best.exe, kind: best.kind, version: best.version, prefix: best.prefix, source: best.source, found };
  }
  const hasTooOld = found.some((f) => f.version !== null || f.source === "legacy");
  return {
    ok: false,
    reason: hasTooOld ? "too-old" : "not-found",
    minVersion: MIN_VERSION,
    found,
    hint: `Run with --install (once authorized) to download a SHA-256-verified RNL Viewer >= ${MIN_VERSION} into ${cacheRoot()}, install from https://github.com/${REPO}/releases, or set RNL_VIEWER.`,
  };
}

function commandExists(cmd) {
  const exts = process.platform === "win32" ? [".exe", ".cmd", ".bat", ""] : [""];
  for (const dir of (process.env.PATH || "").split(path.delimiter).filter(Boolean)) {
    for (const ext of exts) {
      if (isFile(path.join(dir, cmd + ext))) return true;
    }
  }
  return false;
}

async function discoverLatestTag() {
  if (commandExists("gh")) {
    const r = spawnSync("gh", ["api", `repos/${REPO}/releases?per_page=100`], {
      stdio: ["ignore", "pipe", "pipe"],
      windowsHide: true,
      timeout: 15000,
      encoding: "utf8",
    });
    if (r.status === 0) {
      try {
        const tag = selectLatestViewerTag(JSON.parse(r.stdout));
        if (tag && compareSemver(tag, MIN_VERSION) >= 0) return tag;
      } catch {
        // Fall through to fetch.
      }
    }
  }
  try {
    const res = await fetch(`https://api.github.com/repos/${REPO}/releases?per_page=100`, {
      headers: { Accept: "application/vnd.github+json", "User-Agent": "rnl-skill-panel" },
      signal: AbortSignal.timeout(15000),
    });
    if (res.ok) {
      const tag = selectLatestViewerTag(await res.json());
      if (tag && compareSemver(tag, MIN_VERSION) >= 0) return tag;
    }
  } catch {
    // Fall back to the pinned release tag.
  }
  return DEFAULT_TAG;
}

async function downloadFile(url, dest) {
  const res = await fetch(url, {
    headers: { "User-Agent": "rnl-skill-panel" },
    redirect: "follow",
  });
  if (!res.ok || !res.body) throw new Error(`HTTP ${res.status} downloading ${url}`);
  await pipeline(Readable.fromWeb(res.body), createWriteStream(dest));
}

async function sha256File(filePath) {
  const hash = createHash("sha256");
  await pipeline(createReadStream(filePath), hash);
  return hash.digest("hex").toLowerCase();
}

async function installViewer(requestedTag) {
  const tag = requestedTag || (await discoverLatestTag());
  const spec = assetForPlatform(tag);
  if (compareSemver(spec.version, MIN_VERSION) < 0) {
    throw new Error(`Requested viewer tag ${tag} is below minimum required version ${MIN_VERSION}`);
  }
  if (!spec.supported) return { ok: false, ...spec };

  const root = cacheRoot();
  mkdirSync(root, { recursive: true });
  const finalDir = path.join(root, `viewer-${spec.version}`);
  const existingExe = findBinaryInDir(finalDir);
  if (existingExe) {
    const probed = probeBinary({ exe: existingExe, source: "cache", legacy: false });
    if (probed.sv && compareSemver(probed.sv, MIN_VERSION) >= 0) {
      return { ok: true, cached: true, tag, version: probed.version, exe: probed.exe, kind: probed.kind, prefix: probed.prefix };
    }
  }

  const tmpDir = path.join(root, `.tmp-${spec.version}-${process.pid}-${Date.now()}`);
  const extractDir = path.join(tmpDir, "extract");
  mkdirSync(extractDir, { recursive: true });
  const assetPath = path.join(tmpDir, spec.asset);
  const sumsPath = path.join(tmpDir, "SHA256SUMS.txt");

  try {
    let downloaded = false;
    if (commandExists("gh")) {
      const gh = spawnSync(
        "gh",
        ["release", "download", tag, "--repo", REPO, "--pattern", spec.asset, "--pattern", "SHA256SUMS.txt", "--dir", tmpDir, "--clobber"],
        { stdio: ["ignore", "pipe", "pipe"], windowsHide: true, encoding: "utf8" },
      );
      if (gh.status === 0 && isFile(assetPath) && isFile(sumsPath)) downloaded = true;
    }
    if (!downloaded) {
      await downloadFile(spec.sha256Url, sumsPath);
      await downloadFile(spec.url, assetPath);
    }

    const expected = parseSha256Sums(readFileSync(sumsPath, "utf8"), spec.asset);
    const actual = await sha256File(assetPath);
    if (actual !== expected) {
      throw new Error(`SHA-256 mismatch for ${spec.asset}: expected ${expected}, got ${actual}`);
    }

    if (spec.kind === "zip") {
      const ps = spawnSync(
        "powershell.exe",
        [
          "-NoProfile",
          "-NonInteractive",
          "-Command",
          "$ProgressPreference = 'SilentlyContinue'; Expand-Archive -LiteralPath $env:RNL_ZIP -DestinationPath $env:RNL_DEST -Force",
        ],
        {
          env: { ...process.env, RNL_ZIP: assetPath, RNL_DEST: extractDir },
          stdio: ["ignore", "pipe", "pipe"],
          windowsHide: true,
          encoding: "utf8",
        },
      );
      if (ps.status !== 0) throw new Error(`Expand-Archive failed: ${(ps.stderr || ps.stdout || "").trim()}`);
    } else {
      const tar = spawnSync("tar", ["-xzf", assetPath, "-C", extractDir], {
        stdio: ["ignore", "pipe", "pipe"],
        windowsHide: true,
        encoding: "utf8",
      });
      if (tar.status !== 0) throw new Error(`tar extraction failed: ${(tar.stderr || tar.stdout || "").trim()}`);
    }

    const exeInExtract = findBinaryInDir(extractDir);
    if (!exeInExtract) throw new Error(`Extracted ${spec.asset} did not contain an RNL Viewer binary`);
    const probed = probeBinary({ exe: exeInExtract, source: "cache", legacy: false });
    if (!probed.sv || compareSemver(probed.sv, MIN_VERSION) < 0) {
      throw new Error(`Extracted viewer version (${probed.version || "unknown"}) is below ${MIN_VERSION}`);
    }

    rmSync(finalDir, { recursive: true, force: true });
    renameSync(extractDir, finalDir);
    const exe = findBinaryInDir(finalDir);
    if (!exe) throw new Error(`Moved viewer directory did not contain an RNL Viewer binary`);
    return {
      ok: true,
      cached: false,
      tag,
      version: probed.version,
      exe,
      kind: probed.kind,
      prefix: probed.prefix,
      sha256: actual,
    };
  } finally {
    rmSync(tmpDir, { recursive: true, force: true });
  }
}

async function resolveOrInstall(opts) {
  const found = locateViewer();
  if (found.ok) return found;
  if (!opts.install) return found;
  return installViewer(opts.tag);
}

// A session file is a credential. Publish only fully written, private files.
function atomicFile(file, data) {
  mkdirSync(path.dirname(file), { recursive: true });
  const temp = path.join(path.dirname(file), ".rnl-" + randomUUID());
  try {
    writeFileSync(temp, data, { mode: 0o600, flag: "wx" });
    renameSync(temp, file);
  } finally {
    rmSync(temp, { force: true });
  }
}

function nativePath(file) {
  return process.platform === "win32" ? file.replace(/^\/([A-Za-z]:\/)/, "$1") : file;
}

function canonical(file) {
  const name = path.resolve(nativePath(file));
  let parent = name;
  while (!existsSync(parent) && path.dirname(parent) !== parent) parent = path.dirname(parent);
  const resolved = path.resolve(realpathSync(parent), path.relative(parent, name));
  return process.platform === "win32" ? resolved.toLowerCase() : resolved;
}

function samePath(a, b) {
  return canonical(a) === canonical(b);
}

function checkSite(site, ...files) {
  if (!site) return;
  const root = canonical(site);
  for (const file of files.filter(Boolean)) {
    // The file can be a link now, but an atomic rename replaces the link itself.
    const target = path.join(canonical(path.dirname(file)), path.basename(file));
    for (const name of [target, canonical(file)]) {
      const rel = path.relative(root, name);
      if (!path.isAbsolute(rel) && rel !== ".." && !rel.startsWith(".." + path.sep)) {
        throw new Error("Keep private session and URL files outside --site");
      }
    }
  }
}

function protectSources(output, entry, sources) {
  const root = entry && path.isAbsolute(nativePath(entry)) ? path.dirname(nativePath(entry)) : null;
  for (const source of sources) {
    if (typeof source !== "string" || !source) continue;
    const file = nativePath(source);
    if (path.isAbsolute(file)) {
      protect(output, [file]);
    } else {
      if (root) protect(output, [path.resolve(root, file)]);
      // A panel sync can change directories without rewriting the original session entry.
      const suffix = path.normalize(file).replace(/^(\.\.[\\/])+/, "");
      if (canonical(output).endsWith(path.sep + (process.platform === "win32" ? suffix.toLowerCase() : suffix))) {
        throw new Error("Output could overwrite a relative source file");
      }
    }
  }
}

function protect(file, sources) {
  if (file && sources.some(s => s && samePath(file, s))) throw new Error("Output would overwrite a protected input or another output");
}

function integer(value, min, max) {
  if (!/^\d+$/.test(value) || Number(value) < min || Number(value) > max) {
    throw new Error(`Expected an integer from ${min} to ${max}`);
  }
  return Number(value);
}

function controlSession(url, token) {
  const match = /^http:\/\/(?:127\.0\.0\.1|localhost):(\d+)(?:\/control)?\/?$/i.exec(url);
  if (!match) throw new Error("Expected an HTTP loopback control URL with a port");
  const port = integer(match[1], 1, 65535);
  if (typeof token !== "string" || !/^[A-Za-z0-9._~-]+$/.test(token)) throw new Error("Invalid or missing control credential");
  return { version: 1, kind: "control", port, url: `http://127.0.0.1:${port}`, token };
}

function saveSession(file, session) {
  if (existsSync(file)) {
    const old = readFileSync(file, "utf8");
    if (old.trim()) {
      let data;
      try { data = JSON.parse(old); } catch { throw new Error("Refusing to replace a non-session file"); }
      if (data?.version !== 1 || data.kind !== session.kind) throw new Error("Expected a matching session file");
    }
  }
  atomicFile(file, JSON.stringify({ ...session, updatedAt: String(Date.now()) }) + "\n");
}

function readSession(file) {
  const text = readFileSync(file, "utf8").trim();
  if (!text.startsWith("{")) return { kind: "panel", ...extractPortAndKey(text), file };
  let data;
  try { data = JSON.parse(text); } catch { throw new Error("Invalid session JSON"); }
  if (data.version === 1 && data.kind === "control") {
    const session = controlSession(data.url, data.token);
    if (session.port === data.port) return { ...session, file, entry: data.entry };
  }
  if (data.version === 1 && data.kind === "panel" && typeof data.url === "string") {
    const { port, key } = extractPortAndKey(data.url);
    if (key && key === data.key && port === data.port) return { kind: "panel", port, key, file, entry: data.entry };
  }
  throw new Error("Invalid session record");
}

function controlToken(name) {
  if (name !== undefined) return process.env[name];
  return process.env.RNL_CONTROL_TOKEN || process.env.RNL_VIEWER_CONTROL;
}

function discover(opts) {
  if (opts.tokenEnv !== undefined && !opts.controlUrl) throw new Error("--token-env requires --control-url");
  const direct = opts.url || opts.urlEnv || opts.port != null;
  const file = opts.sessionFile || opts.urlFile || opts.fromUrlFile;
  if ([opts.sessionFile, opts.urlFile, opts.fromUrlFile].filter(Boolean).length > 1) throw new Error("Choose one session file");
  if (opts.controlUrl) {
    if (file || direct) throw new Error("Choose one session target");
    return controlSession(opts.controlUrl, controlToken(opts.tokenEnv));
  }
  if (file || (!direct && process.env.RNL_VIEWER_SESSION)) {
    const session = readSession(file || process.env.RNL_VIEWER_SESSION);
    if (session.kind === "control" && (direct || opts.keyEnv)) throw new Error("Choose one session target");
    if (session.kind === "panel") {
      if (opts.keyEnv) session.key = process.env[opts.keyEnv];
      else session.key ||= process.env.RNL_PANEL_KEY;
      if (opts.port != null) session.port = integer(opts.port, 1, 65535);
    }
    return session;
  }
  return { kind: "panel", ...readConnection({ ...opts, port: opts.port ?? null }, true) };
}

// Do not echo credentials even if a peer includes them in a diagnostic.
function publicText(value, session) {
  const text = String(value).replace(/#k=[^\s"']+/gi, "[redacted]");
  const secret = session?.token || session?.key;
  return secret ? text.replaceAll(secret, "[redacted]") : text;
}

function problem(code, message) {
  return Object.assign(new Error(message), { sessionCode: code });
}

// Use a direct IPv4 connection, even for localhost. Never follow redirects or use a proxy.
async function controlRequest(session, body, timeout = 120) {
  const signal = AbortSignal.timeout(timeout * 1000);
  let route = body ? "/control" : "/control/health";
  for (;;) {
    let status, data;
    try {
      const response = await new Promise((resolve, reject) => {
        const req = httpRequest({
          hostname: "127.0.0.1", port: session.port, path: route, agent: false, signal,
          method: body ? "POST" : "GET",
          headers: { Authorization: "Bearer " + session.token, "Content-Type": "application/json" },
        }, resolve);
        req.on("error", reject);
        req.end(body ? JSON.stringify(body) : undefined);
      });
      status = response.statusCode;
      const chunks = [];
      for await (const chunk of response) chunks.push(chunk);
      data = JSON.parse(Buffer.concat(chunks).toString("utf8"));
    } catch (error) {
      if (signal.aborted) throw problem("timeout", "Control request timed out");
      if (error instanceof SyntaxError) throw problem("protocol", "Invalid control response");
      throw problem("connection", "Cannot reach the control bridge");
    }
    if (status === 202 && Number.isSafeInteger(data?.id) && data.id > 0) {
      route = "/control/result?id=" + data.id;
      body = null;
      await delay(150, undefined, { signal }).catch(() => { throw problem("timeout", "Control request timed out"); });
      continue;
    }
    if (status !== 200 || data?.ok !== true) {
      const code = data?.reason || (status === 403 ? "forbidden" : "failed");
      throw problem(publicText(code, session), publicText(data?.message || data?.error || "Control request failed", session));
    }
    return data;
  }
}

function commandArgs(pairs) {
  const flat = normalizeExecArgs(pairs);
  const args = Object.create(null);
  for (let i = 0; i < flat.length; i += 2) {
    const pair = flat[i + 1], at = pair.indexOf("="), value = pair.slice(at + 1);
    try { args[pair.slice(0, at)] = flat[i] === "--json" || value === "true" || value === "false" ? JSON.parse(value) : value; }
    catch { throw new Error("Invalid JSON argument"); }
  }
  return args;
}

function panelCall(session, args, timeout = 60) {
  const viewer = locateViewer();
  if (!viewer.ok) throw problem("not-found", "No compatible viewer found");
  const run = spawnSync(viewer.exe, [...viewer.prefix, ...args, "--port", String(session.port), "--timeout", String(timeout)], {
    windowsHide: true, encoding: "utf8", maxBuffer: 16 * 1024 * 1024,
    env: mergeNoProxy({ ...process.env, RNL_PANEL_KEY: session.key, RNL_PANEL_REPORT_REASON: "1" }),
  });
  if (run.error) throw problem("spawn", "Could not run the viewer");
  let answer;
  try { answer = JSON.parse(run.stdout.trim().split(/\r?\n/).at(-1)); }
  catch { throw problem("protocol", "Missing panel receipt"); }
  if (run.status !== 0 || answer?.ok !== true) {
    let code = answer?.reason || answer?.code || "failed";
    // Older bridges forward a page error without its reason.
    if (code === "page" && ["A dialog is open in the panel.", "A sketch draft is currently being edited in the panel.",
      "Panel session is syncing updates from another tab."].includes(answer.error)) code = "busy";
    throw problem(publicText(code, session), publicText(answer?.error || "Panel request failed", session));
  }
  return answer;
}

function sessionOptions(cmd, argv) {
  const strings = ["session-file", "url-file", "control-url", "token-env", "url", "url-env", "key-env", "port", "timeout"];
  const flags = [];
  if (cmd === "review") {
    strings.push("id", "layer", "source", "offset", "limit", "pull-out", "json-out");
    flags.push("force", "keep", "no-context", "no-marks");
  } else if (cmd === "sync") {
    strings.push("manifest", "entry", "level", "site", "lang", "from-url-file", "retries", "retry-delay");
    flags.push("include-std", "auto-include", "no-browser");
  } else if (cmd === "save") flags.push("check");
  const options = Object.fromEntries([...strings.map(k => [k, { type: "string" }]), ...flags.map(k => [k, { type: "boolean" }])]);
  let parsed;
  try { parsed = parseArgs({ args: argv, options, allowPositionals: cmd === "sync" }); }
  catch { throw new Error("Invalid " + cmd + " arguments. See --help."); }
  if (parsed.positionals.length > 1) throw new Error("Expected at most one file");
  const opts = { file: parsed.positionals[0] };
  for (const [name, value] of Object.entries(parsed.values)) {
    if (value === "") throw new Error("Missing value for --" + name);
    opts[name.replace(/-([a-z])/g, (_, ch) => ch.toUpperCase())] = value;
  }
  if (opts.timeout !== undefined) opts.timeout = integer(opts.timeout, 1, 3600);
  return opts;
}

function requirePanel(session) {
  if (!session.port || !KEY_RE.test(session.key || "")) throw new Error("An existing panel session is required");
}

async function runSession([action, ...argv]) {
  if (!["save", "status"].includes(action)) throw new Error("Expected session save or status");
  const opts = sessionOptions(action, argv);
  let session;
  if (action === "save") {
    if (!opts.sessionFile || Boolean(opts.url || opts.controlUrl) === Boolean(opts.port) || opts.urlFile || opts.urlEnv || opts.keyEnv || (opts.url && opts.controlUrl)) {
      throw new Error("Use --session-file with either --url or --port");
    }
    session = controlSession(opts.url || opts.controlUrl || "http://127.0.0.1:" + opts.port, controlToken(opts.tokenEnv));
  } else session = discover(opts);
  const result = { ok: true, op: "session " + action, kind: session.kind, port: session.port };
  if (session.kind === "panel") requirePanel(session);
  else if (action === "status" || opts.check) {
    const health = await controlRequest(session, null, opts.timeout);
    if (typeof health.ready !== "boolean") throw problem("protocol", "Invalid health reply");
    result.ready = health.ready;
  }
  if (action === "save") saveSession(opts.sessionFile, session);
  printJson(result);
  return 0;
}

// A large review may need more pages than the bridge admits in one second.
async function reviewRequest(session, body, timeout) {
  for (let retry = 0; ; retry++) {
    try { return await controlRequest(session, body, timeout); }
    catch (error) {
      if (error.sessionCode !== "too-fast" || retry >= 5) throw error;
      await delay(250);
    }
  }
}

// Both transports return the same page. Advance by the actual count, since a
// drawing-heavy page may hit the response budget well before the requested limit.
async function review(session, opts) {
  const { kind } = session;
  const args = { withMarks: !opts.noMarks, withContext: !opts.noContext };
  for (const k of ["id", "layer", "source"]) if (opts[k] !== undefined) args[k] = opts[k];
  if (opts.limit !== undefined) args.limit = integer(opts.limit, 1, 200);
  args.offset = integer(opts.offset ?? 0, 0, Number.MAX_SAFE_INTEGER);
  const auto = opts.limit === undefined && opts.offset === undefined;
  if ((opts.force || opts.keep) && !opts.pullOut) throw new Error("--force and --keep require --pull-out");
  protect(opts.jsonOut, [session.file, opts.pullOut, session.entry]);
  let pulled;
  if (opts.pullOut) {
    if (kind !== "panel") throw new Error("--pull-out requires a panel");
    protect(opts.pullOut, [session.file, session.entry]);
    const flags = ["--panel-pull", "--out", path.resolve(opts.pullOut)];
    if (opts.force) flags.push("--force");
    if (opts.keep) flags.push("--keep");
    const { pendingCount, path: output, bytes } = panelCall(session, flags, opts.timeout);
    pulled = { pendingCount, path: output, bytes };
  }
  let state = kind === "control" && opts.jsonOut
    ? (await reviewRequest(session, { state: true }, opts.timeout)).result : null;
  let bundle;
  for (;;) {
    const command = "list-comments";
    const reply = kind === "control" ? await reviewRequest(session, { command, args }, opts.timeout)
      : panelCall(session, ["--panel-exec", command, ...Object.entries(args).flatMap(([k, v]) => ["--json", k + "=" + JSON.stringify(v)])], opts.timeout);
    const page = reply.result;
    if (!Array.isArray(page?.comments) || !Number.isSafeInteger(page.total) || page.total < 0 || page.offset !== args.offset) {
      throw problem("protocol", "Invalid review page");
    }
    if (bundle && (page.level !== bundle.level || page.host !== bundle.host || page.total !== bundle.total ||
        page.revision?.document_sha256 !== bundle.revision?.document_sha256)) {
      throw problem("stale", "The document changed while reading comments");
    }
    bundle ??= { ...page, comments: [] };
    bundle.comments.push(...page.comments);
    if (!auto) break;
    args.offset += page.comments.length;
    if (args.offset > page.total) throw problem("stale", "Review exceeded the reported comment count");
    if (!page.truncated && args.offset === page.total) break;
    if (!page.comments.length) throw problem("busy", "Review pagination made no progress");
    delete bundle.truncated;
  }
  const meta = { ok: true, op: "review", kind, level: bundle.level, host: bundle.host, total: bundle.total,
    returned: bundle.comments.length, ...(pulled ? { pulled } : {}) };
  const result = { ...meta, ...bundle };
  if (!opts.jsonOut) return result;
  if (kind === "panel" && !bundle.revision?.sources?.length) {
    state = panelCall(session, ["--panel-exec", "state"], opts.timeout).result;
  }
  const out = path.resolve(nativePath(opts.jsonOut));
  const entry = state?.file?.path;
  protectSources(out, entry && path.isAbsolute(nativePath(entry)) ? entry : session.entry, [
    entry, ...(state?.files ?? []), ...(bundle.revision?.sources ?? []).map(f => f.path),
    ...(bundle.revision?.comment_files ?? []),
  ]);
  const text = JSON.stringify(result, null, 2) + "\n";
  atomicFile(out, text);
  return { ...meta, path: out, bytes: Buffer.byteLength(text) };
}

async function sync(session, opts) {
  checkSite(opts.site, session.file);
  const retries = integer(opts.retries ?? 2, 0, 10);
  const wait = integer(opts.retryDelay ?? 400, 0, 30000);
  const { kind } = session;
  const flags = ["--panel-push", "--no-browser"];
  if (kind === "panel") {
    if (Boolean(opts.file) === Boolean(opts.manifest) || (opts.entry && !opts.manifest)) throw new Error("Use FILE or --manifest PATH [--entry NAME]");
    if (opts.includeStd) flags.push("--include-std");
    if (opts.autoInclude) flags.push("--auto-include");
    for (const k of ["level", "site", "lang", "entry"]) if (opts[k]) flags.push("--" + k, opts[k]);
    if (opts.manifest) flags.push("--manifest");
    flags.push(path.resolve(opts.manifest || opts.file));
  } else if (opts.manifest || opts.entry || opts.lang || opts.site || opts.level || opts.autoInclude || opts.includeStd) {
    throw new Error("Control sync supports reload of the current file only");
  }
  for (let attempts = 1; ; attempts++) {
    const meta = { ok: true, op: "sync", kind, attempts, reloaded: true };
    try {
      if (kind === "panel") {
        const { result } = panelCall(session, flags, opts.timeout);
        if (result?.reloaded !== true || !Number.isSafeInteger(result.rev) || result.rev < 0) throw problem("protocol", "Missing panel reload confirmation");
        return { ...meta, rev: result.rev, entry: result.entry, level: result.level, ...(result.persisted === false ? { persisted: false } : {}) };
      }
      const { result } = await controlRequest(session, { state: true }, opts.timeout);
      if (!result?.file?.path) throw problem("not-found", "No file is open");
      if (opts.file) {
        const current = nativePath(result.file.path);
        const entry = path.isAbsolute(current) ? current : session.entry && nativePath(session.entry);
        if (!entry || !path.isAbsolute(entry)) {
          throw problem("stale", "Cannot verify the full file path. Omit FILE to reload the current document or open the target first.");
        }
        if (!samePath(opts.file, entry)) throw problem("stale", "The requested file is not the current entry. Open it first.");
      }
      const receipt = await controlRequest(session, { command: "reload" }, opts.timeout);
      if (receipt.waiting || receipt.result === false) throw problem("waiting", "Reload was not confirmed. Check the viewer.");
      const { result: after } = await controlRequest(session, { state: true }, opts.timeout);
      if (after?.dialog || !after?.file?.path || !after.circuit) throw problem("failed", "No active circuit confirmed after reload");
      return { ...meta, circuit: after.circuit, file: after.file };
    } catch (error) {
      if (attempts > retries || !["busy", "timeout"].includes(error.sessionCode)) throw error;
      await delay(wait);
    }
  }
}

function readConnection(opts, allowDefaultEnvUrl) {
  let port = null;
  if (opts.port !== null) {
    if (!/^\d+$/.test(opts.port) || Number(opts.port) < 1 || Number(opts.port) > 65535) {
      throw new Error(`Invalid port: ${opts.port}`);
    }
    port = Number(opts.port);
  }
  let key = null;
  if (opts.keyEnv) {
    key = process.env[opts.keyEnv] || "";
    if (!key) throw new Error(`Environment variable ${opts.keyEnv} is empty or unset`);
  }
  let urlText = null;
  if (opts.url) urlText = opts.url;
  else if (opts.urlEnv) {
    urlText = process.env[opts.urlEnv] || "";
    if (!urlText) throw new Error(`Environment variable ${opts.urlEnv} is empty or unset`);
  } else if (opts.fromUrlFile) {
    const previous = readSession(opts.fromUrlFile);
    if (previous.kind !== "panel") throw new Error("Push requires a panel");
    port ??= previous.port;
    key ||= previous.key;
  } else if (opts.urlFile && allowDefaultEnvUrl) {
    urlText = readFileSync(opts.urlFile, "utf8");
  } else if (allowDefaultEnvUrl && !port && process.env.RNL_PANEL_URL) {
    urlText = process.env.RNL_PANEL_URL;
  }
  if (urlText) {
    const parsed = extractPortAndKey(urlText);
    if (!port) port = parsed.port;
    if (!key && parsed.key) key = parsed.key;
  }
  if (!key && process.env.RNL_PANEL_KEY) key = process.env.RNL_PANEL_KEY;
  return { port, key };
}

export function redactPanelLine(line) {
  return String(line).replace(/#k=[^\s"']+/gi, "#k=[REDACTED]").replace(/\bkey=[^\s"']+/gi, "key=[REDACTED]");
}

export function createPushHeaderFilter({ urlFile = null, sessionFile = null, entry, reused = false, writeFile, writeStdout, onAbort }) {
  let buf = "";
  let headerLines = [];
  let passthrough = false;
  const abort = (code, message) => {
    headerLines = [];
    buf = "";
    passthrough = true;
    onAbort(code, message);
  };
  return {
    push(chunk) {
      const text = typeof chunk === "string" ? chunk : chunk.toString("utf8");
      if (passthrough) {
        writeStdout(redactPanelLine(text));
        return;
      }
      buf += text;
      while (true) {
        const nl = buf.indexOf("\n");
        if (nl === -1) break;
        const line = buf.slice(0, nl).replace(/\r$/, "");
        buf = buf.slice(nl + 1);
        if (headerLines.length === 0) {
          if (!/^https?:\/\//i.test(line)) {
            writeStdout(redactPanelLine(line) + "\n");
            passthrough = true;
            if (buf) writeStdout(redactPanelLine(buf));
            buf = "";
            return;
          }
          headerLines.push(line);
        } else {
          headerLines.push(line);
          const m = line.match(/^panel:\s+port=(\d+)\s+key=\S+$/);
          if (!m) {
            abort("protocol", "Unexpected panel header from viewer");
            return;
          }
          if (sessionFile) {
            try {
              const url = headerLines[0];
              const { port, key } = extractPortAndKey(url);
              const check = extractPortAndKey(line);
              if (!key || key !== check.key || port !== check.port) throw new Error("Inconsistent panel header");
              saveSession(sessionFile, { version: 1, kind: "panel", port, key, url, entry });
            } catch {
              abort("io", "Cannot save the panel session");
              return;
            }
          }
          if (urlFile) {
            try {
              writeFile(urlFile, headerLines.join("\n") + "\n");
            } catch (err) {
              abort("io", `Failed to write --url-file: ${err && err.message ? err.message : String(err)}`);
              return;
            }
          }
          const ready = { ok: true, ready: true, port: Number(m[1]) };
          if (sessionFile) ready.sessionFile = sessionFile;
          if (urlFile) ready.urlFile = urlFile;
          if (reused) ready.reused = true;
          writeStdout(JSON.stringify(ready) + "\n");
          headerLines = [];
          passthrough = true;
          if (buf) writeStdout(redactPanelLine(buf));
          buf = "";
          return;
        }
      }
    },
    end() {
      if (!passthrough && (headerLines.length || buf)) {
        if (headerLines.length > 0) {
          abort("protocol", "Viewer exited before completing panel header");
        } else {
          writeStdout(redactPanelLine(buf));
        }
        buf = "";
      }
    },
  };
}

function printJson(obj, session) {
  const data = session ? JSON.stringify(obj, (_, value) => typeof value === "string" ? publicText(value, session) : value) : JSON.stringify(obj);
  process.stdout.write(data + "\n");
}

function fail(code, error, exitCode = 1) {
  printJson({ ok: false, code, error: String(error) });
  return exitCode;
}

function usage() {
  return `usage: node scripts/panel.mjs <command> [options]

Commands:
  which [--install] [--tag viewer-vX.Y.Z]
      Locate an RNL Viewer >= ${MIN_VERSION} (prints JSON). Uses FileVersion on Windows
      and never runs bare --version.
  install [--tag viewer-vX.Y.Z]
      Download and SHA-256-verify the portable Viewer archive into the user cache
      (Windows x64 ZIP or Linux x64 tar.gz; prints manual instructions on macOS).
  push [options] (FILE | --manifest PATH [--entry LOGICAL_PATH])
      Push a netlist or a local Format 3 manifest to an ephemeral ?shell=panel.
      With --entry or over 128 files, send an indexed snapshot of the selected
      entry and dependencies. Push again with --entry to change the entry.
      Remote files are not fetched. The default is --no-browser.
      Options: --install, --tag TAG, --lang TAG, --level NAME, --port P,
               --key-env VAR, --url URL, --url-env VAR, --from-url-file PATH,
               --timeout SEC, --include-std, --auto-include, --open-browser,
               --site DIR, --redact,
               --url-file PATH (saves the two private header lines with mode 0600
               and prints redacted JSON instead of the raw key).
      Note:    --from-url-file reads port and key from an existing URL file without
               overwriting it. Targeting an existing session (--from-url-file,
               --port, --url, or --url-env) redacts #k= and key= on stdout by default.
  session save --session-file PATH (--url URL | --port P) [--token-env VAR] [--check]
  session status [session options]
  review [session options] [--no-marks] [--no-context] [--id ID] [--layer NAME]
         [--source FILE] [--offset N] [--limit N] [--pull-out FILE [--force] [--keep]] [--json-out FILE]
  sync [session options] [FILE | --manifest PATH [--entry NAME]] [--retries N] [--retry-delay MS]
      Session options: --session-file PATH, --url-file PATH, or --control-url URL
      with optional --token-env VAR. Use --timeout SEC to bound a request.
      By default, read RNL_CONTROL_TOKEN, then RNL_VIEWER_CONTROL if empty or unset.
      With --token-env VAR, read only VAR. In VS Code, pass RNL_VIEWER_CONTROL_URL explicitly
      via --url for session save or --control-url for a direct request.
      Push can write a private --session-file PATH. Exec can use either session kind.
  exec [options] COMMAND [--arg K=V]... [--json K=JSON]...
      Run a panel command (auto-promotes known numeric/array --arg keys to --json).
      Options: --port P, --key-env VAR, --url URL, --url-env VAR, --url-file PATH,
               --out FILE, --timeout SEC.
  pull [options]
      Pull unsaved comments/sketches from an open panel.
      Options: --port P, --key-env VAR, --url URL, --url-env VAR, --url-file PATH,
               --out FILE, --force, --keep, --timeout SEC.

Environment:
  RNL_VIEWER_SESSION  Fallback path to a private session file.
  RNL_VIEWER      Explicit viewer executable path.
  RNL_PANEL_KEY   Session key (never passed on argv).
  RNL_PANEL_URL   Fallback panel URL for exec/pull when --port is omitted.
`;
}

function takeValue(argv, i, flag) {
  if (i + 1 >= argv.length) throw new Error(`${flag} requires a value`);
  return argv[i + 1];
}

async function runPush(argv) {
  const opts = {
    install: false,
    tag: null,
    lang: null,
    level: null,
    port: null,
    keyEnv: null,
    url: null,
    urlEnv: null,
    fromUrlFile: null,
    timeout: null,
    includeStd: false,
    autoInclude: false,
    openBrowser: false,
    redact: false,
    site: null,
    urlFile: null,
    file: null,
    manifest: null,
    entry: null,
  };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--session-file") opts.sessionFile = takeValue(argv, i++, a);
    else if (a === "--manifest" && !opts.manifest) opts.manifest = takeValue(argv, i++, a);
    else if (a === "--entry" && !opts.entry) opts.entry = takeValue(argv, i++, a);
    else if (a === "--install") opts.install = true;
    else if (a === "--include-std") opts.includeStd = true;
    else if (a === "--auto-include") opts.autoInclude = true;
    else if (a === "--open-browser") opts.openBrowser = true;
    else if (a === "--no-browser") opts.openBrowser = false;
    else if (a === "--redact") opts.redact = true;
    else if (a === "--tag") opts.tag = takeValue(argv, i++, a);
    else if (a === "--lang") opts.lang = takeValue(argv, i++, a);
    else if (a === "--level") opts.level = takeValue(argv, i++, a);
    else if (a === "--port") opts.port = takeValue(argv, i++, a);
    else if (a === "--key-env") opts.keyEnv = takeValue(argv, i++, a);
    else if (a === "--url") opts.url = takeValue(argv, i++, a);
    else if (a === "--url-env") opts.urlEnv = takeValue(argv, i++, a);
    else if (a === "--from-url-file") opts.fromUrlFile = takeValue(argv, i++, a);
    else if (a === "--timeout") opts.timeout = takeValue(argv, i++, a);
    else if (a === "--site") opts.site = takeValue(argv, i++, a);
    else if (a === "--url-file") opts.urlFile = takeValue(argv, i++, a);
    else if (a === "--key") throw new Error("Do not pass --key on argv; set RNL_PANEL_KEY or pass --key-env");
    else if (a.startsWith("-")) throw new Error(`Unknown push option: ${a}`);
    else if (opts.file) throw new Error(`Unexpected extra argument: ${a}`);
    else opts.file = a;
  }
  if (!opts.file && !opts.manifest) throw new Error("push requires a netlist FILE or --manifest PATH");
  if (opts.file && opts.manifest) throw new Error("Choose either FILE or --manifest PATH");
  if (opts.entry && !opts.manifest) throw new Error("--entry requires --manifest");
  if (opts.urlFile && opts.fromUrlFile) {
    const normPath = (p) => (process.platform === "win32" ? path.resolve(p).toLowerCase() : path.resolve(p));
    if (normPath(opts.urlFile) === normPath(opts.fromUrlFile)) {
      throw new Error("Do not pass the same path to --url-file and --from-url-file; omit --url-file to reuse a session");
    }
  }
  const absFile = path.resolve(opts.manifest ?? opts.file);
  checkSite(opts.site, opts.sessionFile, opts.urlFile, opts.fromUrlFile);
  protect(opts.sessionFile, [opts.urlFile, opts.fromUrlFile, absFile]);
  if (!isFile(absFile)) return fail("not-found", `File not found: ${absFile}`);

  const conn = readConnection(opts, false);
  if (opts.fromUrlFile && !conn.key) {
    throw new Error("--from-url-file is missing a session key (#k= or key=); set RNL_PANEL_KEY or pass a full panel URL file");
  }
  const hasSessionTarget = Boolean(opts.port !== null || opts.url || opts.urlEnv || opts.fromUrlFile);
  const reused = hasSessionTarget && Boolean(conn.key);
  const viewer = await resolveOrInstall(opts);
  if (!viewer.ok) {
    printJson(viewer);
    return 1;
  }

  const args = [...viewer.prefix, "--panel-push"];
  if (!opts.openBrowser) args.push("--no-browser");
  if (conn.port) args.push("--port", String(conn.port));
  if (opts.lang) args.push("--lang", opts.lang);
  if (opts.level) args.push("--level", opts.level);
  if (opts.timeout) args.push("--timeout", opts.timeout);
  if (opts.site) args.push("--site", path.resolve(opts.site));
  if (opts.includeStd) args.push("--include-std");
  if (opts.autoInclude) args.push("--auto-include");
  if (opts.manifest) args.push("--manifest");
  args.push(absFile);
  if (opts.entry) args.push("--entry", opts.entry);

  const env = mergeNoProxy(process.env);
  if (conn.key) env.RNL_PANEL_KEY = conn.key;

  return new Promise((resolve) => {
    const child = spawn(viewer.exe, args, { stdio: ["ignore", "pipe", "pipe"], windowsHide: true, env });
    child.stderr.on("data", (chunk) => process.stderr.write(chunk));

    let aborted = false;
    const shouldFilter = Boolean(opts.sessionFile || opts.urlFile || opts.redact || reused);
    if (!shouldFilter) {
      child.stdout.on("data", (chunk) => process.stdout.write(chunk));
    } else {
      const target = opts.urlFile ? path.resolve(opts.urlFile) : null;
      const filter = createPushHeaderFilter({
        urlFile: target,
        sessionFile: opts.sessionFile && path.resolve(opts.sessionFile), entry: absFile,
        reused,
        writeFile(dest, content) {
          atomicFile(dest, content);
        },
        writeStdout(text) {
          process.stdout.write(text);
        },
        onAbort(code, message) {
          aborted = true;
          if (!child.killed) child.kill("SIGTERM");
          fail(code, message);
        },
      });
      child.stdout.on("data", (chunk) => filter.push(chunk));
      child.stdout.on("end", () => filter.end());
    }

    const forward = (sig) => {
      if (!child.killed) child.kill(sig);
    };
    process.once("SIGINT", forward);
    process.once("SIGTERM", forward);
    child.on("error", (err) => {
      process.off("SIGINT", forward);
      process.off("SIGTERM", forward);
      resolve(fail("spawn", err.message));
    });
    child.on("close", (code, signal) => {
      process.off("SIGINT", forward);
      process.off("SIGTERM", forward);
      if (aborted) resolve(1);
      else resolve(typeof code === "number" ? code : signal ? 128 : 1);
    });
  });
}

// Redact credentials in decoded values, never in JSON syntax or arbitrary RNL key assignments.
function panelOutput(stdout, key) {
  const text = stdout.toString("utf8");
  let data;
  try { data = JSON.parse(text); }
  catch { return redactPanelLine(text.replaceAll(key, "[redacted]")); }
  return JSON.stringify(data, (_, value) => typeof value === "string"
    ? value.replaceAll("#k=" + key, "[redacted]").replaceAll("key=" + key, "[redacted]").replaceAll(key, "[redacted]")
    : value) + "\n";
}

async function runExecOrPull(mode, argv) {
  const isExec = mode === "exec";
  const opts = {
    port: null,
    keyEnv: null,
    url: null,
    urlEnv: null,
    urlFile: null,
    out: null,
    timeout: null,
    force: false,
    keep: false,
    command: null,
    pairs: [],
  };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === "--session-file") opts.sessionFile = takeValue(argv, i++, a);
    else if (isExec && a === "--control-url") opts.controlUrl = takeValue(argv, i++, a);
    else if (isExec && a === "--token-env") opts.tokenEnv = takeValue(argv, i++, a);
    else if (a === "--port") opts.port = takeValue(argv, i++, a);
    else if (a === "--key-env") opts.keyEnv = takeValue(argv, i++, a);
    else if (a === "--url") opts.url = takeValue(argv, i++, a);
    else if (a === "--url-env") opts.urlEnv = takeValue(argv, i++, a);
    else if (a === "--url-file") opts.urlFile = takeValue(argv, i++, a);
    else if (a === "--out") opts.out = takeValue(argv, i++, a);
    else if (a === "--timeout") opts.timeout = takeValue(argv, i++, a);
    else if (!isExec && a === "--force") opts.force = true;
    else if (!isExec && a === "--keep") opts.keep = true;
    else if (isExec && (a === "--arg" || a === "--json")) {
      opts.pairs.push({ flag: a, value: takeValue(argv, i++, a) });
    } else if (a === "--key") {
      throw new Error("Do not pass --key on argv; set RNL_PANEL_KEY or pass --key-env");
    } else if (a.startsWith("-")) {
      throw new Error(`Unknown ${mode} option: ${a}`);
    } else if (isExec && !opts.command) {
      opts.command = a;
    } else {
      throw new Error(`Unexpected argument for ${mode}: ${a}`);
    }
  }
  if (isExec && !opts.command) throw new Error("exec requires a COMMAND");
  const conn = discover(opts);
  if (conn.kind === "control") {
    if (!isExec || opts.out) throw new Error("Pull and --out require a panel");
    const body = ["list", "state"].includes(opts.command) ? { [opts.command]: true }
      : { command: opts.command, args: commandArgs(opts.pairs) };
    printJson(await controlRequest(conn, body, integer(opts.timeout ?? 120, 1, 3600)), conn);
    return 0;
  }

  const viewer = locateViewer();
  if (!viewer.ok) {
    printJson(viewer);
    return 1;
  }
  if (!conn.port) throw new Error(`${mode} requires --port, --url, --url-env, --url-file, or RNL_PANEL_URL`);
  if (!conn.key) throw new Error(`${mode} requires RNL_PANEL_KEY, --key-env, or a panel URL containing #k=`);

  const args = [...viewer.prefix, isExec ? "--panel-exec" : "--panel-pull", "--port", String(conn.port)];
  if (opts.out) args.push("--out", path.resolve(opts.out));
  if (opts.timeout) args.push("--timeout", opts.timeout);
  if (!isExec && opts.force) args.push("--force");
  if (!isExec && opts.keep) args.push("--keep");
  if (isExec) args.push(opts.command, ...normalizeExecArgs(opts.pairs));

  const env = mergeNoProxy(process.env);
  env.RNL_PANEL_KEY = conn.key;
  const r = spawnSync(viewer.exe, args, { stdio: ["ignore", "pipe", "pipe"], windowsHide: true, env });
  if (r.error) return fail("spawn", r.error.message);
  if (r.stdout && r.stdout.length) process.stdout.write(panelOutput(r.stdout, conn.key));
  if (r.stderr && r.stderr.length) process.stderr.write(r.stderr);
  return typeof r.status === "number" ? r.status : 1;
}

export async function main(argv = process.argv.slice(2)) {
  const [cmd, ...rest] = argv;
  if (!cmd || cmd === "--help" || cmd === "-h" || cmd === "help") {
    process.stdout.write(usage());
    return 0;
  }
  if (rest.length === 1 && (rest[0] === "--help" || rest[0] === "-h")) {
    process.stdout.write(usage());
    return 0;
  }
  try {
    if (argv.some(a => /^--(?:key|token)(?:=|$)/.test(a))) throw new Error("Use RNL_PANEL_KEY or RNL_CONTROL_TOKEN instead of argv credentials");
    if (rest.includes("--session-file") && !rest[rest.indexOf("--session-file") + 1]) throw new Error("--session-file requires a path");
    if (cmd === "session") return await runSession(rest);
    if (cmd === "review" || cmd === "sync") {
      const opts = sessionOptions(cmd, rest);
      const session = discover(opts);
      if (session.kind === "panel") requirePanel(session);
      printJson(await (cmd === "review" ? review : sync)(session, opts), session);
      return 0;
    }
    if (cmd === "which") {
      const opts = { install: false, tag: null };
      for (let i = 0; i < rest.length; i++) {
        if (rest[i] === "--install") opts.install = true;
        else if (rest[i] === "--tag") opts.tag = takeValue(rest, i++, rest[i]);
        else throw new Error(`Unknown which option: ${rest[i]}`);
      }
      const res = await resolveOrInstall(opts);
      printJson(res);
      return res.ok ? 0 : 1;
    }
    if (cmd === "install") {
      let tag = null;
      for (let i = 0; i < rest.length; i++) {
        if (rest[i] === "--tag") tag = takeValue(rest, i++, rest[i]);
        else throw new Error(`Unknown install option: ${rest[i]}`);
      }
      const res = await installViewer(tag);
      printJson(res);
      return res.ok ? 0 : 1;
    }
    if (cmd === "push") return await runPush(rest);
    if (cmd === "exec" || cmd === "pull") return await runExecOrPull(cmd, rest);
    return fail("usage", `Unknown command: ${cmd}. Run with --help for usage.`, 2);
  } catch (err) {
    if (err.sessionCode) return fail(err.sessionCode, err.message);
    return fail("error", publicText(err?.message ?? err), 2);
  }
}

function isDirectRun() {
  if (!process.argv[1]) return false;
  const norm = (p) => {
    const r = (() => {
      try {
        return realpathSync(p);
      } catch {
        return path.resolve(p);
      }
    })();
    return process.platform === "win32" ? r.toLowerCase() : r;
  };
  return norm(fileURLToPath(import.meta.url)) === norm(process.argv[1]);
}

if (isDirectRun()) {
  process.exitCode = await main();
}
