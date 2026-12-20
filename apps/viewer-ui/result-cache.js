// The cache of what the core gives for each file, for loading a design file by file (notes of the Viewer line,
// per-file loading): a result is kept so that its file is not interpreted again while the file and what it used are
// the same. A result is kept under a key (`cacheKey`) with the inputs it records, and on the way out it is given only
// when the caller's `valid(inputs)` says they still hold; one that does not is dropped. It is kept in memory for the
// page alone, within a limit in bytes, and the least recently used results go first; a limit of 0 keeps nothing.
// A value is kept as it is given, and given as it is kept: never copied. The page tests set `rnlFreezeKept` on the page
// (tests/viewer/viewer.js): each value is then frozen through as it is kept, so that a later write into it fails.
// Nothing is written to the browser's storage: `removeOldStore` deletes the store of results that earlier versions of
// the page kept in the site's IndexedDB. Nothing here knows what a result holds: it is any value JSON writes.

import { STORAGE_PREFIX } from "./storage-prefix.js";

const MIB = 1024 * 1024;
/** The memory a page gives to results, by default: the desktop viewer's own cache has as much. */
export const MEMORY_LIMIT = 256 * MIB;
/** A result larger than this share of a limit is not kept there: it would push out everything else. */
const LARGEST_SHARE = 4;

/** Freeze `value` and every object in it (the page tests). Typed arrays / ArrayBuffers cannot be frozen. */
function freeze(value) {
  const stack = [value];
  while (stack.length) {
    const v = stack.pop();
    if (v === null || typeof v !== "object" || Object.isFrozen(v)) continue;
    if (v instanceof ArrayBuffer || ArrayBuffer.isView(v)) continue;
    Object.freeze(v);
    for (const k of Object.keys(v)) stack.push(v[k]);
  }
}

/**
 * About how many bytes `value` takes in memory: binary buffers (`ArrayBuffer` / typed arrays) count
 * at their actual `byteLength`, while JSON-shaped values count at two bytes a character, escapes aside.
 * Unlike `JSON.stringify(value).length`, it makes no text.
 */
export function sizeOf(value) {
  let chars = 0;
  let rawBytes = 0;
  const stack = [value];
  while (stack.length) {
    const v = stack.pop();
    if (typeof v === "string") chars += v.length + 2;
    else if (typeof v === "number") {
      chars += Number.isInteger(v) && v >= 0 && v < 1e6 ? (v < 10 ? 1 : v < 100 ? 2 : v < 1000 ? 3 : v < 1e4 ? 4 : v < 1e5 ? 5 : 6) : String(v).length;
    } else if (typeof v === "boolean") chars += 5;
    else if (v === null || typeof v !== "object") chars += 4;
    else if (v instanceof ArrayBuffer || ArrayBuffer.isView(v)) {
      rawBytes += v.byteLength;
    } else if (Array.isArray(v)) {
      chars += 1 + Math.max(v.length, 1);
      for (let k = 0; k < v.length; k++) stack.push(v[k]);
    } else {
      chars += 1;
      for (const key in v) {
        if (v[key] === undefined) continue;
        chars += key.length + 4;
        stack.push(v[key]);
      }
    }
  }
  return chars * 2 + rawBytes;
}

/** `value` as JSON with the keys of every object sorted, so that the same value is the same text however it was built. */
function canonical(value) {
  if (Array.isArray(value)) return `[${value.map(canonical).join(",")}]`;
  if (value && typeof value === "object") {
    return `{${Object.keys(value).sort().filter((k) => value[k] !== undefined).map((k) => `${JSON.stringify(k)}:${canonical(value[k])}`).join(",")}}`;
  }
  return JSON.stringify(value ?? null);
}

/** Lowercase hexadecimal SHA-256 of raw bytes (`Uint8Array` or `ArrayBuffer`). */
export async function sha256Hex(bytes) {
  const view = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  const digest = await crypto.subtle.digest("SHA-256", view);
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

/**
 * Independently verify `bytes` against an optional `{ sha256?, size? }` integrity constraint.
 * Returns `true` when `integrity` is absent or all present constraints match.
 */
export async function verifyIntegrity(bytes, integrity) {
  if (!integrity) return true;
  const view = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  if (integrity.size !== undefined && integrity.size !== null && view.byteLength !== integrity.size) return false;
  if (typeof integrity.sha256 === "string" && integrity.sha256.length > 0) {
    const actual = await sha256Hex(view);
    if (actual !== integrity.sha256.toLowerCase()) return false;
  }
  return true;
}

/**
 * Canonical content cache key scoped by `(PhysicalKey, integrityConstraint, TrustOrigin)` so
 * independent callers never poison each other's integrity or trust verification.
 */
export function contentCacheKey({ physicalKey, integrity = null, trustOrigin = "local" }) {
  const normIntegrity = integrity
    ? {
        sha256: typeof integrity.sha256 === "string" ? integrity.sha256.toLowerCase() : null,
        size: integrity.size ?? null,
      }
    : null;
  return cacheKey({ kind: "content", physicalKey, integrity: normIntegrity, trustOrigin });
}

/** The key of a result: the SHA-256, in hexadecimal, of `parts` written as canonical JSON. */
export async function cacheKey(parts) {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(canonical(parts)));
  return [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

/**
 * Delete the store of results that the page kept in the site's IndexedDB before it kept them in memory alone (the
 * database `results` after the page's storage prefix), so that nothing of it is left on the computer. A browser that has
 * none, or refuses, is left as it is.
 */
export function removeOldStore(name = "results") {
  try {
    if (typeof indexedDB !== "undefined") indexedDB.deleteDatabase(STORAGE_PREFIX + name);
  } catch { /* nothing to delete, or not ours to */ }
}

/**
 * Unified evictable memory-only cache for a page, keeping `content`, `outline`, and `reading`
 * entries under one `memoryLimit` byte budget (256 MiB by default; nothing is ever written to
 * disk or IndexedDB). Supports `inflight` deduplication, working-set pinning (non-evictable while
 * `memoryLimit > 0`), `(PhysicalKey, integrityConstraint, TrustOrigin)` content verification, and
 * `effectiveRulesVersion` invalidation of derived (`outline` / `reading`) entries.
 *
 * A value is kept as it is given, not copied: what holds it must not change it.
 * A result kept with `counted: false`, such as an outline or raw content entry, takes its room
 * like any other but is not among the `entries`, `hits` and `misses` reported by `stats()`.
 */
export class ResultCache {
  constructor({ memoryLimit = MEMORY_LIMIT } = {}) {
    this.memory = new Map(); // key → { value, inputs, size, counted, category, physicalKey? }, LRU first
    this.memoryUsed = 0;
    this.memoryLimit = memoryLimit;
    this.hits = 0;
    this.misses = 0;
    this.inflight = new Map(); // dedupKey → Promise
    this.activeRaw = new Map(); // physicalKey → { promise, refs } held only while a caller is active
    this.pinned = new Set(); // non-evictable working-set keys (while memoryLimit > 0)
    this.rulesVersion = null;
  }

  /** Deduplicate concurrent async loads sharing `key`. */
  dedupe(key, loader) {
    if (this.inflight.has(key)) return this.inflight.get(key);
    const promise = Promise.resolve().then(loader).finally(() => {
      if (this.inflight.get(key) === promise) this.inflight.delete(key);
    });
    this.inflight.set(key, promise);
    return promise;
  }

  /** Pin `key` in the active working set so LRU eviction skips it while `memoryLimit > 0`. */
  pin(key) {
    if (key) this.pinned.add(key);
  }

  /** Remove `key` from the active working set and trim memory if over budget. */
  unpin(key) {
    if (key && this.pinned.delete(key)) this.trimMemory();
  }

  /** Replace the active working-set pin set (unpinning previous documents) and trim if needed. */
  setPinned(keys = []) {
    this.pinned = new Set([...keys].filter(Boolean));
    this.trimMemory();
  }

  /** Whether `key` is currently pinned in the working set. */
  isPinned(key) {
    return this.pinned.has(key);
  }

  /**
   * Update the active `effectiveRulesVersion`. When it changes from a previous version, all derived
   * (`outline` and `reading`) entries are invalidated while raw `content` entries remain cached.
   */
  setRulesVersion(version) {
    if (version === this.rulesVersion) return false;
    const changed = this.rulesVersion !== null;
    this.rulesVersion = version;
    if (changed) this.invalidateDerived();
    return changed;
  }

  /** Drop all derived (`outline` and `reading`) entries while preserving `content` entries. */
  invalidateDerived() {
    for (const [key, entry] of [...this.memory.entries()]) {
      if (entry.category !== "content") this.forget(key);
    }
  }

  /** Drop cached `content` entries matching `physicalKey` (e.g. after a file edit or explicit reload). */
  invalidateContent(physicalKey) {
    for (const [key, entry] of [...this.memory.entries()]) {
      if (entry.category === "content" && entry.physicalKey === physicalKey) this.forget(key);
    }
  }

  /**
   * Look up or fetch physical resource bytes under `(PhysicalKey, integrityConstraint, TrustOrigin)`.
   * Concurrent requests for the same `physicalKey` share a single `fetchRaw` call via `activeRaw`,
   * while each caller independently verifies its own `integrity` constraint so a mismatched caller
   * fails with `kind = "integrity-mismatch"` without poisoning verified entries.
   *
   * If previously cached bytes for the same `physicalKey` do not satisfy a new `integrity`
   * constraint (e.g. a remote URL updated to a new hash), falls back to a fresh `fetchRaw` instead
   * of blocking the refresh with stale cached bytes.
   */
  async getOrFetchContent({
    physicalKey,
    integrity = null,
    trustOrigin = "local",
    fetchRaw,
    counted = false,
    evict = true,
    forceReload = false,
  }) {
    const key = await contentCacheKey({ physicalKey, integrity, trustOrigin });
    if (!forceReload) {
      const existing = await this.get(key, async () => true, { counted });
      if (existing) {
        return {
          bytes: existing.bytes,
          contentType: existing.contentType ?? null,
          finalUrl: existing.finalUrl ?? null,
          cached: true,
        };
      }
    } else {
      this.invalidateContent(physicalKey);
    }

    // Reuse already-cached bytes for the same physical resource ONLY when they already satisfy
    // this caller's integrity constraint; otherwise fall back to a fresh shared download.
    let reused = null;
    if (!forceReload) {
      for (const entry of this.memory.values()) {
        if (entry.category === "content" && entry.physicalKey === physicalKey && entry.value?.bytes) {
          if (await verifyIntegrity(entry.value.bytes, integrity)) {
            reused = entry.value;
            break;
          }
        }
      }
    }

    let rawHolder = null;
    try {
      let raw = reused;
      if (!raw) {
        const rawKey = forceReload ? `reload:${physicalKey}` : physicalKey;
        rawHolder = this.activeRaw.get(rawKey);
        if (!rawHolder) {
          const promise = Promise.resolve().then(async () => {
            const fetched = await fetchRaw();
            const bytes = fetched?.bytes instanceof Uint8Array
              ? fetched.bytes
              : new Uint8Array(fetched?.bytes ?? fetched ?? []);
            return {
              bytes,
              contentType: fetched?.contentType ?? null,
              finalUrl: fetched?.finalUrl ?? null,
            };
          });
          rawHolder = { promise, refs: 0, key: rawKey };
          this.activeRaw.set(rawKey, rawHolder);
        }
        rawHolder.refs += 1;
        raw = await rawHolder.promise;
      }

      if (!reused && !(await verifyIntegrity(raw.bytes, integrity))) {
        const err = new Error(`Integrity check failed for ${physicalKey}.`);
        err.kind = "integrity-mismatch";
        throw err;
      }

      const stored = { bytes: raw.bytes, contentType: raw.contentType, finalUrl: raw.finalUrl };
      await this.put(key, stored, [], { counted, evict, category: "content", physicalKey });
      return { ...stored, cached: false };
    } finally {
      if (rawHolder) {
        rawHolder.refs -= 1;
        if (rawHolder.refs <= 0 && this.activeRaw.get(rawHolder.key) === rawHolder) {
          this.activeRaw.delete(rawHolder.key);
        }
      }
    }
  }

  /** The value kept under `key` when `valid(inputs)` says that what it was made from still holds; null otherwise. */
  async get(key, valid = async () => true, { counted = true } = {}) {
    const entry = this.memory.get(key);
    if (!entry || !(await valid(entry.inputs))) {
      if (entry && this.memory.get(key) === entry) this.forget(key);
      if (counted) this.misses++;
      return null;
    }
    if (counted) this.hits++;
    this.remember(key, entry);
    return entry.value;
  }

  /**
   * The value kept under `key` when `valid(inputs)` says that what it was made from still holds, as `get` gives it, but
   * looked at only: it counts as no hit or miss, is not made the most recently used, and is not dropped when it does not
   * hold. Null otherwise.
   */
  async peek(key, valid = async () => true) {
    const entry = this.memory.get(key);
    return entry && (await valid(entry.inputs)) ? entry.value : null;
  }

  /**
   * Keep `value`, made from `inputs`, under `key`; with `evict` false, only into the room that is free, nothing else
   * going for it (a reading preloaded). Whether it was kept.
   */
  async put(key, value, inputs = [], { counted = true, evict = true, category = "reading", physicalKey = null } = {}) {
    if (globalThis.rnlFreezeKept === true) freeze(value);
    const size = sizeOf(value);
    const free = this.memoryLimit - this.memoryUsed + (this.memory.get(key)?.size ?? 0);
    if (this.fits(size) && (evict || size <= free)) {
      const entry = { value, inputs, size, counted, category, ...(physicalKey ? { physicalKey } : {}) };
      this.remember(key, entry);
      this.trimMemory();
      return true;
    }
    if (evict) this.forget(key);
    return false;
  }

  /** Whether the memory has no room left. */
  full() { return this.memoryUsed >= this.memoryLimit; }

  async delete(key) {
    this.forget(key);
  }

  /** A new limit, in bytes; what no longer fits goes, the least recently used first. */
  async setLimits({ memoryLimit = this.memoryLimit } = {}) {
    this.memoryLimit = memoryLimit;
    this.trimMemory();
  }

  /** Empty the memory, and count again from 0, unless `counts` is false. */
  async clear({ counts = true } = {}) {
    this.memory.clear();
    this.memoryUsed = 0;
    if (counts) this.hits = this.misses = 0;
  }

  /** What is kept, for File › Memory Cache: the entries and bytes in memory, the limit, hits and misses. */
  stats() {
    let entries = 0;
    for (const entry of this.memory.values()) if (entry.counted !== false) entries++;
    return { kind: "readings", entries, used: this.memoryUsed, limit: this.memoryLimit, hits: this.hits, misses: this.misses };
  }

  /** Detailed breakdown by cache category (`content`, `outline`, `reading`), pins, inflight, and rules version. */
  breakdown() {
    const byCategory = {
      content: { entries: 0, used: 0 },
      outline: { entries: 0, used: 0 },
      reading: { entries: 0, used: 0 },
    };
    for (const entry of this.memory.values()) {
      const bucket = byCategory[entry.category] ?? byCategory.reading;
      bucket.entries += 1;
      bucket.used += entry.size;
    }
    return {
      used: this.memoryUsed,
      limit: this.memoryLimit,
      totalEntries: this.memory.size,
      byCategory,
      pinned: this.pinned.size,
      inflight: this.inflight.size,
      rulesVersion: this.rulesVersion,
    };
  }

  /** Whether a result of `size` bytes is kept in memory at all. */
  fits(size) { return this.memoryLimit > 0 && size * LARGEST_SHARE <= this.memoryLimit; }

  remember(key, entry) {
    this.forget(key);
    this.memory.set(key, entry);
    this.memoryUsed += entry.size;
  }

  forget(key) {
    const old = this.memory.get(key);
    if (!old) return;
    this.memory.delete(key);
    this.memoryUsed -= old.size;
  }

  trimMemory() {
    if (this.memoryLimit <= 0) {
      this.memory.clear();
      this.memoryUsed = 0;
      return;
    }
    for (const [key, entry] of this.memory) {
      if (this.memoryUsed <= this.memoryLimit) break;
      if (this.pinned.has(key)) continue;
      this.memory.delete(key);
      this.memoryUsed -= entry.size;
    }
  }
}
