// Controlled network access policy, consent dialog, and base64 transport decoding for Desktop and Local shells.
//
// Persistent `network-access` defaults to `false` on desktop/local hosts.
// A `"session"` grant stays strictly in memory for the current document/window: it is never persisted
// to storage or transferred to a new window. Background preloads (`foreground: false`) never open a dialog.

import { append, m, setText, tr } from "./i18n.js";
import { decide, modal } from "./dialog.js";
import { shell } from "./shell.js";
import { load, save } from "./util.js";

export const NETWORK_SETTING = "network-access";
export const FETCH_PURPOSES = new Set(["manifest", "file", "package", "update"]);
export const FETCH_ERROR_KINDS = new Set([
  "not-found",
  "network-denied",
  "offline",
  "integrity-mismatch",
  "fetch-failed",
]);

let sessionGranted = false;
let pendingConsent = null;

/** Decode a standard base64 string (shared by Desktop IPC and Local HTTP) into bytes. */
export function decodeBase64(base64) {
  if (typeof base64 !== "string" || base64.length === 0) return new Uint8Array(0);
  const binary = atob(base64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

/** Structured error matching `rnl_net::FetchErrorKind` 1:1. */
export class NetworkFetchError extends Error {
  constructor(kind, message, { origin = null, url = "", status = null } = {}) {
    super(message);
    this.name = "NetworkFetchError";
    this.kind = FETCH_ERROR_KINDS.has(kind) ? kind : "fetch-failed";
    this.origin = origin;
    this.url = url;
    this.status = typeof status === "number" && Number.isFinite(status) ? status : null;
  }
}

/**
 * Format a compact error code/type label for a network or remote-resource failure
 * (e.g. `HTTP 502 (fetch-failed)`, `HTTP 404 (not-found)`, or `fetch-failed`).
 */
export function formatNetworkErrorCode(error) {
  const status = typeof error?.status === "number" && Number.isFinite(error.status) ? error.status : null;
  const kind = typeof error?.kind === "string" && error.kind ? error.kind : "";
  if (status !== null && kind) return `HTTP ${status} (${kind})`;
  if (status !== null) return `HTTP ${status}`;
  if (kind) return kind;
  return "";
}

/**
 * Build localized paragraphs describing a failed remote or mounted resource fetch,
 * surfacing file name, remote URL, error code/type, and underlying reason.
 */
export function formatNetworkFailureParagraphs(error, { label = "", url = "" } = {}) {
  const targetUrl = String(url || error?.url || "").trim();
  const code = formatNetworkErrorCode(error);
  const rawReason = error instanceof Error
    ? error.message
    : (typeof error?.message === "string" ? error.message : String(error ?? ""));
  const reason = rawReason.trim() || String(m("Unknown network error."));
  const paragraphs = [];
  if (label) paragraphs.push(m`Could not load ${label}.`);
  if (targetUrl) paragraphs.push(m`URL: ${targetUrl}`);
  if (code) paragraphs.push(m`Error: ${code}`);
  paragraphs.push(m`Reason: ${reason}`);
  return paragraphs;
}

/** Whether persistent `network-access` is enabled (`false` by default). */
export function networkAccessEnabled() {
  return load(NETWORK_SETTING, false) === true;
}

/** Whether this document/window has an active in-memory session grant. */
export function isNetworkSessionGranted() {
  return sessionGranted;
}

/** Whether network access is currently permitted for this document/window. */
export function isNetworkAllowed() {
  return networkAccessEnabled() || sessionGranted;
}

/** Reset the in-memory per-window session grant (never touches persistent settings). */
export function resetNetworkSessionGrant() {
  sessionGranted = false;
}

/** Notify listeners (such as the File › Allow Network Access menu check) of the current state. */
export function notifyNetworkAccess(enabled = networkAccessEnabled()) {
  if (typeof window !== "undefined") {
    window.dispatchEvent(new CustomEvent("network-access-changed", { detail: { enabled: enabled === true, session: sessionGranted } }));
  }
}

/**
 * Update the persistent `network-access` setting (only via explicit user action).
 * Turning it off also clears any temporary session grant in this window.
 */
export async function setNetworkAccess(enabled, { persist = true } = {}) {
  const next = enabled === true;
  if (!next) sessionGranted = false;
  if (persist) await save(NETWORK_SETTING, next);
  notifyNetworkAccess(next);
  return next;
}

/** Toggle File › Allow Network Access (person-only command; never exposed to agents or manifests). */
export async function toggleNetworkAccess(value = !networkAccessEnabled()) {
  if (modal()) {
    notifyNetworkAccess(networkAccessEnabled());
    return networkAccessEnabled();
  }
  return setNetworkAccess(value, { persist: true });
}

const LOCAL_TRUSTS = new Set(["local-user", "local-agent"]);

/** Whether `source` (or its entry source) belongs to a remote trust origin. */
export function isRemoteSource(source, activeShell = shell) {
  const entry = source?.entrySource ?? source;
  if (!entry) return false;
  return entry.remote === true || entry.trust === "remote"
    || (activeShell?.platform === "desktop" && typeof entry.url === "string" && /^https?:\/\//i.test(entry.url));
}

/**
 * Whether `source` (or its entry source) is trust-isolated from local disk, user Library pool,
 * and global L3 PATH fallback (covers `remote`, `offline-archive`, `embed-inline`, `panel-snapshot`,
 * and any explicit `isolated: true` or non-local `trust` origin).
 */
export function isIsolatedSource(source, activeShell = shell) {
  const entry = source?.entrySource ?? source;
  if (!entry) return false;
  if (entry.isolated === true || isRemoteSource(entry, activeShell)) return true;
  return typeof entry.trust === "string" && entry.trust.length > 0 && !LOCAL_TRUSTS.has(entry.trust);
}

/** Extract `scheme://host[:port]` origin from an HTTP(S) URL string, or null. */
export function originOf(url) {
  try {
    const parsed = new URL(url);
    return parsed.protocol === "https:" || parsed.protocol === "http:" ? parsed.origin : null;
  } catch {
    return null;
  }
}

/**
 * Prompt the user when foreground remote access is attempted while `network-access` is off.
 * Returns `"session"`, `"always"`, or `"offline"`.
 */
export function promptNetworkConsent(origin, ask = decide) {
  if (pendingConsent) return pendingConsent;
  pendingConsent = (async () => {
    const box = document.createElement("p");
    box.className = "network-origin";
    const code = document.createElement("code");
    setText(code, origin);
    append(box, code);
    const choice = await ask({
      title: m("Network Access"),
      paragraphs: [
        m("Network access is currently turned off. Allow RNL Viewer to connect to this server?"),
        box,
        m("Allow for this session applies only to this window. Always allow turns on File › Allow Network Access."),
      ],
      action: tr("Allow for this session"),
      others: [tr("Always allow")],
      cancel: tr("Stay offline"),
    });
    if (choice === "Allow for this session") return "session";
    if (choice === "Always allow") return "always";
    return "offline";
  })().finally(() => {
    pendingConsent = null;
  });
  return pendingConsent;
}

/**
 * Apply a user's consent decision (`"session"` | `"always"`) locally and on the active host shell.
 */
async function applyGrant(decision, targetShell) {
  if (decision === "session") {
    if (targetShell?.networkGrant) {
      const res = await targetShell.networkGrant({ scope: "session" });
      if (!res || typeof res !== "object" || res.ok !== true) {
        throw new NetworkFetchError(res?.kind || "network-denied", res?.message || "Network grant failed.");
      }
    }
    sessionGranted = true;
    return;
  }
  if (decision === "always") {
    if (targetShell?.networkGrant) {
      const res = await targetShell.networkGrant({ scope: "always" });
      if (!res || typeof res !== "object" || res.ok !== true) {
        throw new NetworkFetchError(res?.kind || "network-denied", res?.message || "Network grant failed.");
      }
    }
    await setNetworkAccess(true, { persist: true });
    sessionGranted = true;
  }
}

/**
 * Controlled fetch entry point for Desktop, Local, and Web shells.
 *
 * - On Desktop (`shell.networkFetch`) and Local (`capabilities.network === true`), delegates to
 *   the host's `rnl-net` endpoint and decodes base64 `bytes`.
 * - On Local hosts without network capability (`shell.networkOffline === true`), degrades cleanly
 *   to `NetworkFetchError("offline")` without prompting or hitting browser `fetch`.
 * - When `foreground` is `false` (e.g. background prefetch), NEVER opens the consent dialog.
 * - On foreground `network-denied` with `origin`, opens the 3-choice consent modal, grants if
 *   approved, and retries once.
 */
export async function networkFetch({
  url,
  integrity = null,
  accept = null,
  purpose = "file",
  foreground = true,
  signal = null,
  timeoutMs = 15000,
  targetShell = shell,
  prompt = promptNetworkConsent,
  fetcher = typeof fetch === "function" ? fetch : null,
} = {}) {
  if (!FETCH_PURPOSES.has(purpose)) {
    throw new NetworkFetchError("network-denied", `Unsupported network fetch purpose: ${purpose}`, { url });
  }
  const canPrompt = Boolean(foreground && !targetShell?.embed && !targetShell?.panel);

  // Local host that does not advertise capabilities.network degrades cleanly to offline.
  if (targetShell?.networkOffline === true && !targetShell?.networkFetch) {
    throw new NetworkFetchError("offline", "Network access is unavailable on this host.", { url });
  }

  // Host-controlled fetcher (Desktop Tauri IPC or Local HTTP /api/network/fetch).
  if (targetShell?.networkFetch) {
    const request = {
      url,
      purpose,
      ...(integrity ? { integrity } : {}),
      ...(accept ? { accept } : {}),
    };
    let res = await targetShell.networkFetch(request);
    if (!res?.ok && res?.kind === "network-denied" && res?.origin) {
      if (!canPrompt) {
        throw new NetworkFetchError("network-denied", res.message || "Network access is turned off.", {
          origin: res.origin,
          url,
        });
      }
      const decision = await prompt(res.origin);
      if (decision === "offline") {
        const err = new NetworkFetchError("offline", "Network access stayed offline.", { origin: res.origin, url });
        err.stayedOffline = true;
        throw err;
      }
      await applyGrant(decision, targetShell);
      res = await targetShell.networkFetch(request);
    }
    if (
      res?.ok !== true ||
      typeof res.bytes !== "string" ||
      typeof res.finalUrl !== "string" ||
      !res.finalUrl.trim()
    ) {
      throw new NetworkFetchError(res?.kind || "fetch-failed", res?.message || "Network request failed.", {
        origin: res?.origin ?? null,
        url,
        status: res?.status ?? null,
      });
    }
    let bytes;
    try {
      bytes = decodeBase64(res.bytes);
    } catch {
      throw new NetworkFetchError("fetch-failed", "Malformed base64 payload in network response.", { url });
    }
    return {
      ok: true,
      bytes,
      contentType: res.contentType ?? null,
      finalUrl: res.finalUrl,
    };
  }

  // Desktop-platform shell without host IPC (e.g. test fake-shell) still enforces `network-access`.
  if (targetShell?.platform === "desktop" && !isNetworkAllowed()) {
    const origin = originOf(url);
    if (!canPrompt || !origin) {
      throw new NetworkFetchError("network-denied", "Network access is turned off.", { origin, url });
    }
    const decision = await prompt(origin);
    if (decision === "offline") {
      const err = new NetworkFetchError("offline", "Network access stayed offline.", { origin, url });
      err.stayedOffline = true;
      throw err;
    }
    await applyGrant(decision, targetShell);
  }

  if (!fetcher) {
    throw new NetworkFetchError("offline", "Network fetch is unavailable.", { url });
  }
  const stop = new AbortController();
  const abort = () => stop.abort();
  if (signal?.aborted) abort();
  else signal?.addEventListener("abort", abort, { once: true });
  const timer = timeoutMs > 0 ? setTimeout(abort, timeoutMs) : 0;
  try {
    let response;
    try {
      response = await fetcher(url, {
        ...(accept ? { headers: { Accept: accept } } : {}),
        cache: "no-store",
        signal: stop.signal,
      });
    } catch {
      const timedOut = stop.signal.aborted && !signal?.aborted;
      const err = new NetworkFetchError(
        "fetch-failed",
        timedOut
          ? `The server did not respond within ${timeoutMs / 1000} seconds`
          : "The server could not be reached",
        { url },
      );
      err.timedOut = timedOut;
      err.unreachable = !timedOut;
      throw err;
    }
    if (response.status === 404) {
      throw new NetworkFetchError("not-found", `404 ${response.statusText || "Not Found"}`.trim(), {
        url,
        status: 404,
      });
    }
    if (!response.ok) {
      const rateLimited = response.headers?.get?.("x-ratelimit-remaining") === "0";
      const err = new NetworkFetchError(
        "fetch-failed",
        rateLimited
          ? "rate-limit"
          : `${response.status} ${response.statusText || ""}`.trim(),
        { url, status: response.status },
      );
      err.rateLimited = rateLimited;
      throw err;
    }
    const bytes = new Uint8Array(await response.arrayBuffer());
    return {
      ok: true,
      bytes,
      contentType: response.headers?.get?.("content-type") ?? null,
      finalUrl: response.url || url,
    };
  } finally {
    clearTimeout(timer);
    signal?.removeEventListener("abort", abort);
  }
}
