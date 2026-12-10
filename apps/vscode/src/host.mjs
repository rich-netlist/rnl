// What the host of the extension answers the page of one viewer (apps/viewer-ui/shells/vscode.js): the routes of the local
// program's API (crates/rnl-viewer-serve/src/app.rs), with the same answers, and a file of the machine read by its path,
// under the same rules (roots.mjs). It knows nothing of VS Code itself: what it needs of it is given (`platform`).

import { promises as fs } from "node:fs";
import { homedir } from "node:os";
import path from "node:path";

import { MAX_FILE, below, canonical, chosenFile } from "./roots.mjs";
import { machinePath, pagePath } from "./paths.mjs";

/** A request the page may not make, or one that is wrong: said to the page as the program says it. */
class Refused extends Error {}

/**
 * The public packages bundled with the extension (crates/rnl-viewer-files/src/bundled.rs `info`): a folder that holds
 * `<name>/<version>/…` for each package and a lock file `public-packages.json` that says what is in it. Empty when the
 * build bundles none.
 */
export async function bundledInfo(root) {
  if (!root) return {};
  let lock;
  try {
    lock = JSON.parse(await fs.readFile(path.join(root, "public-packages.json"), "utf8"));
  } catch {
    return {};
  }
  const field = (v, key) => (typeof v?.[key] === "string" ? v[key] : "");
  const isFile = (p) => fs.stat(p).then((s) => s.isFile(), () => false);
  const packages = [];
  for (const p of Array.isArray(lock.packages) ? lock.packages : []) {
    const [name, version] = [field(p, "name"), field(p, "version")];
    const file = path.join(root, name, version, `${name}.rnl`);
    if (name && version && (await isFile(file))) packages.push({ name, version, kind: field(p, "kind"), path: pagePath(file) });
  }
  const licenses = (Array.isArray(lock.licenses) ? lock.licenses : []).map((l) => pagePath(path.join(root, field(l, "path"))));
  const entries = await fs.readdir(root, { withFileTypes: true }).catch(() => []);
  const dirs = entries.filter((e) => e.isDirectory() && e.name !== "LICENSES").map((e) => e.name).sort().map((name) => pagePath(path.join(root, name)));
  return { bundled: packages.length > 0, catalog: field(lock, "catalog"), fetched: field(lock, "fetched"), packages, licenses, dirs };
}

/**
 * The host of one page: `initial`, the file it was opened on, as the file system resolves it; `roots`, what it may read;
 * `watcher`, the files it read; `settings`, the user's settings; `bundled`, the folder of the public packages bundled with
 * the extension, or null; `version`, the extension's; `language`, the one VS Code is shown in; `reloadOnChange`, whether a
 * file of the document shown that changes on disk is read again at once.
 */
export class Host {
  constructor({ initial, roots, watcher, settings, bundled = null, version, language, reloadOnChange = false }) {
    Object.assign(this, { initial, roots, watcher, settings, bundled, version, language, reloadOnChange });
    this.bundledRoot = bundled ? canonical(bundled) : Promise.resolve(null);
  }

  /** The answer to one message of the page: `{ value }`, or `{ error }`, which the page throws. */
  async answer(message) {
    try {
      switch (message.kind) {
        case "api":
          return { value: await this.api(message.route, message.method ?? "GET", message.body) };
        case "file":
          return { value: await this.file(message.path) };
        default:
          throw new Refused(`the viewer does not ask "${message.kind}"`);
      }
    } catch (e) {
      return { error: e instanceof Error ? e.message : String(e) };
    }
  }

  /** A route of the program's API, with its query; `body` as the page sent it. */
  async api(route, method, body) {
    const url = new URL(route, "rnl:/");
    const get = method === "GET";
    const param = (name) => url.searchParams.get(name);
    switch (`${method} ${url.pathname}`) {
      case "GET /api/session":
        return {
          version: this.version,
          initial: this.initial ? [pagePath(this.initial)] : [],
          home: pagePath(homedir()),
          allowed: this.roots.list().map((p) => pagePath(p)),
          settings: this.settings.path,
          reloadOnChange: this.reloadOnChange,
          language: this.language,
        };
      case "GET /api/settings":
        return { path: this.settings.path, values: this.settings.values() };
      case "PUT /api/settings":
      case "POST /api/settings": {
        if (typeof body?.key !== "string") throw new Refused("the body is not what is asked: a key and its value");
        await this.settings.set(body.key, body.value ?? null);
        return {};
      }
      case "POST /api/open": {
        const asked = absolute(body?.path);
        const real = await this.roots.openFile(asked);
        await this.watcher.watch(real);
        return { path: pagePath(real) };
      }
      case "POST /api/library":
      case "POST /api/manifest": {
        // a file the page opens that may be a library's manifest (crates/rnl-viewer-serve/src/library.rs), told by its
        // content: a netlist, whose first character other than a blank is not "{", is none
        const real = await chosenFile(absolute(body?.path));
        if (!(await mayBeManifest(real))) return url.pathname === "/api/library" ? { library: null } : { text: null };
        throw new Refused("a library's manifest is not opened in VS Code yet");
      }
      case "GET /api/public-packages":
        return bundledInfo(await this.bundledRoot);
      case "GET /api/changes": {
        await this.watcher.poll();
        const since = Number.parseInt(param("since") ?? "0", 10);
        const { version, changed } = this.watcher.since(Number.isFinite(since) ? since : 0);
        return { version, changed: changed.map((p) => pagePath(p)) };
      }
      default:
        throw new Refused(get || method === "POST" ? `the viewer in VS Code does not answer ${url.pathname} yet` : "no such address");
    }
  }

  /**
   * A file of the machine, by its path as the page names it: its bytes, or the status the program would answer and why
   * (404 when it is not there or is no file, 403 when the page may not read it, 413 when it is too large).
   */
  async file(asked) {
    const p = machinePath(String(asked ?? ""));
    if (!path.isAbsolute(p)) return { status: 403, why: "the path is not absolute" };
    // a file of the public packages bundled with the extension is read as one of an allowed folder is; it is never written
    const root = await this.bundledRoot;
    let real = root ? await canonical(p) : null;
    if (!(real && below(real, root))) {
      try {
        real = await this.roots.check(p, true);
      } catch (e) {
        return { status: 403, why: e.message };
      }
    }
    let stat;
    try {
      stat = await fs.stat(real);
    } catch (e) {
      return { status: 404, why: `${real}: ${e.message}` };
    }
    if (!stat.isFile()) return { status: 404, why: `${real} is not a file` };
    if (stat.size > MAX_FILE) return { status: 413, why: `${real} is too large` };
    let bytes;
    try {
      bytes = await fs.readFile(real);
    } catch (e) {
      return { status: 404, why: `${real}: ${e.message}` };
    }
    await this.watcher.watch(real);
    // (an ArrayBuffer of its own, which a message carries as it is)
    return { bytes: bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) };
  }
}

/** How much of a file is read to tell a library's manifest from a netlist (rnl_viewer_files::library `manifest_text`). */
const HEAD = 512;

/** Whether the file may be a library's manifest: its first character other than a blank, after a byte order mark, is "{". */
async function mayBeManifest(real) {
  const file = await fs.open(real, "r");
  try {
    const { buffer, bytesRead } = await file.read(Buffer.alloc(HEAD), 0, HEAD, 0);
    let head = buffer.subarray(0, bytesRead);
    if (head[0] === 0xef && head[1] === 0xbb && head[2] === 0xbf) head = head.subarray(3);
    const first = head.find((b) => ![0x20, 0x09, 0x0a, 0x0d, 0x0c].includes(b));
    return first === 0x7b;
  } finally {
    await file.close();
  }
}

/** The path of the machine of a path the page sent, which must be absolute. */
function absolute(text) {
  if (typeof text !== "string") throw new Refused("the body is not what is asked: a path");
  const p = machinePath(text);
  if (!path.isAbsolute(p)) throw new Refused("the path is not absolute");
  return p;
}
