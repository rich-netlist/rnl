// What the host of the extension answers the page of one viewer (apps/viewer-ui/shells/vscode.js): the routes of the local
// program's API (crates/rnl-viewer-serve/src/app.rs), with the same answers, and a file of the machine read by its path,
// under the same rules (roots.mjs). It knows nothing of VS Code itself: what it needs of it is given (`platform`).

import { promises as fs } from "node:fs";
import { randomUUID } from "node:crypto";
import { homedir } from "node:os";
import path from "node:path";

import { below, canonical, chosenFile, MAX_FILE } from "./roots.mjs";
import { machinePath, pagePath } from "./paths.mjs";
import { destination, encode, fileEncoding, outputBytes, readRegular, saveCopy, saveFiles, statTarget, writeChecked } from "./file-operations.mjs";
import { FolderOutput } from "./folder-output.mjs";
import { planSolvedOutput, writeSolvedOutput } from "./solved-output.mjs";
import { absoluteFile, allowedFile, droppedFile, externalPage, MAX_SESSION } from "./entry-points.mjs";
import { folder, includeFolder, manifestsIn, openManifest, pathListing, readManifest } from "./listings.mjs";
import { caseless, commentEntries, commentFolder, confirmsComment, visibleCommentName } from "./comment-files.mjs";

/** A request the page may not make, or one that is wrong: said to the page as the program says it. */
class Refused extends Error {}
const PATH_GRANTS = "vscode-path-grants";
const paths = (value) => Array.isArray(value) ? value.filter((p) => typeof p === "string") : [];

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
  #chosenFiles = new Set();
  #chosenFolders = new Set();
  #manifests = new Map();
  // A custom editor can be named after the manifest while its editable buffers belong to a unit.
  #libraries = new Set();
  #droppedManifest = null;
  #saveTo = null;
  #outputConflict = null;
  #project = null;
  #solveDestination = null;
  #pendingSolve = null;
  #read = new Map();
  #writes = Promise.resolve();

  constructor({ initial, roots, watcher, settings, bundled = null, version, language, reloadOnChange = false,
    choose, core, configuredPaths = [], platform, startupSession = null, minimal = false, existingGrants = false }) {
    Object.assign(this, { initial, roots, watcher, settings, bundled, version, language, reloadOnChange, choose, core, configuredPaths,
      platform, startupSession, minimal, existingGrants });
    this.bundledRoot = bundled ? canonical(bundled) : Promise.resolve(null);
  }

  async prepareInitial() {
    if (this.existingGrants) await allowedFile(this.initial, this.roots);
    else if (await readManifest(this.initial)) {
      this.#libraries.add(this.initial);
      this.roots.allowOne(this.initial);
    } else await this.roots.openFile(this.initial);
    await this.watcher.watch(this.initial);
  }

  async select(message) {
    if (!this.choose || !["file", "folder", "save"].includes(message.dialog)) throw new Refused("unknown file dialog");
    if (message.dialog === "save" && message.purpose !== "save-solved") {
      this.#saveTo = null;
      this.#outputConflict = null;
    }
    if (message.purpose === "open-project") this.#project = null;
    if (message.purpose === "save-solved") {
      this.#solveDestination = null;
      this.#pendingSolve = null;
    }
    let start;
    try {
      start = await this.roots.check(absolute(message.start), true);
    } catch {
      // The dialog starts from the resource's folder when the page cannot name a permitted starting point.
    }
    const picked = await this.choose({ ...message, start: start ? pagePath(start) : undefined });
    if (!picked) return null;
    switch (message.dialog) {
      case "file": {
        const real = await chosenFile(picked, this.roots);
        this.#chosenFiles.add(real);
        return { path: pagePath(real) };
      }
      case "folder": {
        const real = await folder(picked, this.roots);
        if (message.purpose === "save-solved") this.#solveDestination = { target: await FolderOutput.choose(real) };
        else {
          if (message.purpose === "open-project") this.#project = await FolderOutput.choose(real);
          this.#chosenFolders.add(real);
        }
        return { path: pagePath(real) };
      }
      case "save": {
        const to = await destination(picked, this.roots);
        if (message.purpose === "save-solved") this.#solveDestination = { target: to };
        else this.#saveTo = { file: to, newOnly: message.purpose === "comment-copy" };
        return { path: pagePath(to) };
      }
    }
  }

  /** Validate an agent path against the page's existing grants without adding to them. */
  async agentPath(value, kind) {
    const asked = absoluteFile(absolute(value));
    if (!this.roots.covers(asked)) throw new Refused("the agent path must be visible in a folder the viewer can already read");
    if (kind === "file") return allowedFile(asked, this.roots);
    if (kind === "folder") return folder(await this.roots.check(asked, true), this.roots);
    if (kind !== "write") throw new Refused("the kind of path is file, folder or write");
    const stat = await fs.lstat(asked).catch((error) => {
      if (error.code !== "ENOENT") throw error;
      return null;
    });
    if (stat?.isSymbolicLink()) throw new Refused("an agent cannot write through a link");
    const to = await this.roots.check(asked, stat?.isDirectory() === true);
    if (process.platform === "win32" ? to.toLowerCase() !== asked.toLowerCase() : to !== asked) {
      throw new Refused("an agent cannot write through a link");
    }
    const bundled = await this.bundledRoot;
    if (bundled && below(to, bundled)) throw new Refused("the bundled packages are read only");
    return stat?.isDirectory() ? folder(to, this.roots) : destination(to, this.roots);
  }

  async selectAgent({ path: asked, dialog, purpose, overwrite }) {
    const solved = purpose === "save-solved";
    const grant = { agent: true, overwrite: overwrite === true };
    if (dialog === "file" && !purpose) return { path: pagePath(await this.agentPath(asked, "file")) };
    if (dialog === "folder" && !purpose) return { path: pagePath(await this.agentPath(asked, "folder")) };
    if (dialog === "save" && (!purpose || solved)) {
      const file = await destination(await this.agentPath(asked, "write"), this.roots);
      if (solved) {
        this.#pendingSolve = null;
        this.#solveDestination = { target: file, ...grant };
      } else {
        this.#outputConflict = null;
        this.#saveTo = { file, newOnly: false, ...grant };
      }
      return { path: pagePath(file) };
    }
    if (dialog === "folder" && solved) {
      const dir = await this.agentPath(asked, "write");
      this.#pendingSolve = null;
      this.#solveDestination = { target: await FolderOutput.choose(dir), ...grant };
      return { path: pagePath(dir) };
    }
    throw new Refused("the agent cannot use this file dialog");
  }

  settingsValues() {
    const values = this.settings.values();
    const grants = new Set(paths(values[PATH_GRANTS]));
    const configured = this.configuredPaths.map((p) => pagePath(p));
    const selected = paths(values["search-paths"]).filter((p) => grants.has(p) || this.roots.covers(machinePath(p)));
    if (configured.length || Array.isArray(values["search-paths"])) {
      values["search-paths"] = [...new Set([...configured, ...selected])];
    }
    delete values[PATH_GRANTS];
    return values;
  }

  async keepSetting(key, value) {
    if (typeof key !== "string" || [PATH_GRANTS, "__proto__", "constructor", "prototype"].includes(key)) {
      throw new Refused("the body is not what is asked: a key and its value");
    }
    if (key !== "search-paths") return this.settings.set(key, value);
    const next = paths(value);
    if (next.length > 500) throw new Refused("there are too many PATH folders");
    const previous = new Set(paths(this.settings.values()[PATH_GRANTS]));
    const selected = [];
    const stored = [];
    for (const at of next) {
      const dir = absolute(at);
      if (this.configuredPaths.includes(dir)) continue;
      if (previous.has(at) || this.#chosenFolders.has(dir)) selected.push(at);
      else await this.agentPath(at, "folder").catch(() => { throw new Refused("choose a folder with Add Folder to PATH"); });
      stored.push(at);
    }
    await this.settings.setMany({ [key]: stored, [PATH_GRANTS]: selected });
  }

  async folderAsked(asked) {
    const real = await folder(absolute(asked), this.roots);
    if (!this.#chosenFolders.has(real)) await this.roots.check(real, true);
    return real;
  }

  async manifestAsked(asked) {
    const at = absolute(asked);
    const real = await chosenFile(at, this.roots);
    return (!this.existingGrants && real === this.initial) || this.#chosenFiles.has(real) || this.#manifests.get(at) === real ? real : null;
  }

  // A save from VS Code and a save from the page must check and write in turn.
  #write(operation) {
    const done = this.#writes.then(operation);
    this.#writes = done.catch(() => {});
    return done;
  }

  save(entry, files, overwrite = false, encoding) {
    return this.#write(async () => {
      if (!Array.isArray(files) || files.length > 2000) throw new Refused("save requires a list of edited files");
      const targets = [];
      const changed = [];
      const seen = new Set();
      for (const { path: asked, name, text, read, copy_if_read_only } of files) {
        if ([asked, name, text, read].some((value) => typeof value !== "string")) throw new Refused("invalid edited file");
        const at = located(entry, asked);
        const readFile = this.#read.get(at);
        const prior = readFile?.writable ? readFile.file : null;
        if (!prior || seen.has(prior)) throw new Refused(`${name} was not read as a writable file of this document`);
        if (this.#libraries.has(prior)) throw new Refused("cannot save a netlist over a library manifest");
        const now = await canonical(at);
        if (!now && !overwrite) { changed.push(name); continue; }
        if (now !== prior || await this.roots.check(at, true) !== prior) throw new Refused(`${name} moved or was removed; use Save As to keep the edits`);
        seen.add(prior);
        targets.push({ file: prior, name, text, read, copyIfReadOnly: copy_if_read_only === true });
      }
      if (changed.length) return { changed, written: [] };
      return saveFiles(targets, overwrite === true, encoding, (file) => this.watcher.wrote(file));
    });
  }

  saveAs(body, nativeDestination) {
    return this.#write(async () => {
      const newOnly = body.newOnly === true;
      const grant = nativeDestination ? null : this.#saveTo;
      const to = nativeDestination ? await destination(nativeDestination, this.roots) : await this.chosenDestination(body.to, newOnly);
      if (this.#libraries.size && this.#libraries.has(await canonical(to) ?? to)) {
        throw new Refused("cannot save a netlist over a library manifest");
      }
      const preserve = body.text === undefined || !["utf8", "utf-8"].includes(body.encoding);
      const original = body.source && preserve ? (await readRegular(await this.readable(absolute(body.source)))).bytes : null;
      const output = body.text === undefined && nativeDestination && original ? original : encode(original, body.text, body.encoding);
      const overwrite = !newOnly && body.overwrite === true && (!grant?.agent || grant.overwrite);
      if (!await saveCopy(to, output, overwrite)) return { exists: pagePath(to) };
      this.#saveTo = null;
      if (!grant?.agent) this.#chosenFiles.add(to);
      await this.watcher.watch(to);
      await this.watcher.wrote(to);
      return { path: pagePath(to) };
    });
  }

  async chosenDestination(value, newOnly = false) {
    const asked = absolute(value);
    const grant = this.#saveTo;
    if (asked !== grant?.file || newOnly !== grant.newOnly) throw new Refused("choose the destination in the Save As dialog");
    const to = grant.agent ? await this.agentPath(value, "write") : await destination(asked, this.roots);
    if (this.#saveTo !== grant || to !== asked) throw new Refused("the chosen folder changed; choose the destination again");
    return to;
  }

  createCommentFile(body) {
    return this.#write(async () => {
      const asked = absolute(body?.path);
      if (!visibleCommentName(path.basename(asked))) throw new Refused("choose a visible name ending in .comment.rnl");
      const dir = await commentFolder(path.dirname(asked), this.roots);
      const file = await destination(path.join(dir, path.basename(asked)), this.roots);
      const bundled = await this.bundledRoot;
      if (path.dirname(file) !== dir || (bundled && below(file, bundled))) {
        throw new Refused("choose a writable folder the viewer can already read");
      }
      if (typeof body.text !== "string" || Buffer.byteLength(body.text) > MAX_FILE) throw new Refused("the comment text is missing or too large");
      await writeChecked(file, Buffer.from(body.text), null);
      return { path: pagePath(file) };
    });
  }

  async watchCommentFolder(body) {
    const page = body?.page;
    if (typeof page !== "string" || page.length > 64) throw new Refused("invalid page name");
    const dir = body.folder == null ? null : await commentFolder(absolute(body.folder), this.roots);
    await this.watcher.watchCommentFolder(page, dir, () => commentEntries(dir, this.roots));
    return {};
  }

  writeOutput(asked, bytes, overwrite) {
    return this.#write(async () => {
      const grant = this.#saveTo;
      const to = await this.chosenDestination(asked);
      const output = outputBytes(bytes);
      let stamp = await statTarget(to);
      if (overwrite) {
        if (grant.agent && !grant.overwrite) throw new Refused("the agent must explicitly request overwrite");
        if (this.#outputConflict?.to !== to) throw new Refused("review the existing file before replacing it");
        ({ stamp } = this.#outputConflict);
        this.#outputConflict = null;
      } else if (stamp) {
        this.#outputConflict = { to, stamp };
        return { exists: pagePath(to) };
      }
      await writeChecked(to, output, stamp);
      this.#saveTo = null;
      this.#outputConflict = null;
      await this.watcher.wrote(to);
      return { path: pagePath(to) };
    });
  }

  projectFor(token) {
    if (!this.#project || this.#project.token !== token) throw new Refused("choose the folder to open the project in");
    return this.#project;
  }

  saveSolved(body) {
    return this.#write(async () => {
      const to = absolute(body?.to);
      const wrote = (file) => this.watcher.wrote(file);
      if (body.confirm) {
        const pending = this.#pendingSolve;
        if (pending?.token !== body.confirm || pending.plan.to !== to) throw new Refused("review the existing files before replacing them");
        this.#pendingSolve = null;
        if (body.cancel === true) return null;
        if (pending.agent && (!pending.overwrite || await this.agentPath(body.to, "write") !== to)) {
          throw new Refused("the agent must explicitly request overwrite at its allowed destination");
        }
        return writeSolvedOutput(pending.plan, wrote);
      }
      const one = body.copy?.oneFile === true;
      const grant = this.#solveDestination;
      const chosen = grant?.target;
      if (grant?.agent && await this.agentPath(body.to, "write") !== to) throw new Refused("the chosen destination changed; choose it again");
      if (one) {
        if (chosen !== to || await destination(to, this.roots) !== to) throw new Refused("choose the destination in the Save Solved Copy As dialog");
      } else if (chosen?.root !== to) throw new Refused("choose the folder to save the solved files in");
      const plan = await planSolvedOutput({ copy: body.copy, encoding: body.encoding, to, folder: one ? null : chosen,
        source: (name) => {
          if (!name.startsWith("/") || name.startsWith("/<")) return null;
          let asked;
          try {
            asked = absolute(name);
          } catch {
            // The solver also gives in-memory netlists paths such as /clipboard.sp.
            return null;
          }
          const record = this.#read.get(asked);
          return record ? { ...record, asked } : null;
        } });
      if (this.#solveDestination !== grant) throw new Refused("the chosen destination changed; choose it again");
      this.#solveDestination = null;
      if (!plan.conflicts.length) return writeSolvedOutput(plan, wrote);
      const token = randomUUID();
      this.#pendingSolve = { token, plan, agent: grant?.agent, overwrite: grant?.overwrite };
      return { exists: plan.conflicts[0], conflicts: plan.conflicts, confirm: token };
    });
  }

  /** Packaged assets may be read for a copy, never written by Save. */
  async readable(at) {
    const bundled = await this.bundledRoot;
    const real = bundled ? await canonical(at) : null;
    return real && below(real, bundled) ? real : this.roots.check(at, true);
  }

  /** The answer to one message of the page: `{ value }`, or `{ error }`, which the page throws. */
  async answer(message) {
    try {
      switch (message.kind) {
        case "api":
          return { value: await this.api(message.route, message.method ?? "GET", message.body, message.bytes) };
        case "file":
          return { value: await this.file(message.path) };
        case "choose":
          return { value: await this.select(message) };
        case "choose-agent":
          return { value: await this.selectAgent(message) };
        case "clipboard": {
          const text = await this.platform.readClipboard();
          if (Buffer.byteLength(text) > MAX_SESSION) throw new Refused("The clipboard text exceeds 32 MiB.");
          return { value: text };
        }
        case "browse":
          await this.platform.browse(externalPage(message.url));
          return { value: null };
        case "drop": {
          const file = droppedFile(message.list);
          const real = file && await allowedFile(file, this.roots);
          this.#droppedManifest = real && /\.json$/i.test(real) ? real : null;
          return { value: real ? pagePath(real) : null };
        }
        case "initial-session": {
          const value = this.startupSession;
          this.startupSession = null;
          return { value };
        }
        case "new-window": {
          if (typeof message.session !== "string" || Buffer.byteLength(message.session) > MAX_SESSION) {
            throw new Refused("The viewer session is too large to open in a new tab.");
          }
          const file = await allowedFile(message.file === undefined ? this.initial : absolute(message.file), this.roots);
          await this.platform.openTab(file, this.roots.copy(), message.session);
          return { value: null };
        }
        case "encode-like": {
          const real = await this.readable(absolute(message.path));
          return { value: byteBuffer(encode((await readRegular(real)).bytes, message.text)) };
        }
        default:
          throw new Refused(`the viewer does not ask "${message.kind}"`);
      }
    } catch (e) {
      return { error: e instanceof Error ? e.message : String(e) };
    }
  }

  /** A route of the program's API, with its query; `body` as the page sent it. */
  async api(route, method, body, bytes) {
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
          minimal: this.minimal,
          windowLimit: MAX_SESSION,
          outputBytes: MAX_FILE,
          solvedCopy: true,
          nativeSaveTarget: true,
        };
      case "GET /api/settings":
        return { path: this.settings.path, values: this.settingsValues() };
      case "PUT /api/settings":
      case "POST /api/settings": {
        await this.keepSetting(body?.key, body?.value ?? null);
        return {};
      }
      case "POST /api/open": {
        const file = await chosenFile(absolute(body?.path), this.roots);
        const real = this.#chosenFiles.has(file) ? await this.roots.openFile(file) : await this.roots.check(file, true);
        await this.watcher.watch(real);
        return { path: pagePath(real) };
      }
      case "POST /api/agent-path":
        return { path: pagePath(await this.agentPath(body?.path, body?.kind)) };
      case "POST /api/library":
      case "POST /api/manifest": {
        const dropped = url.pathname === "/api/library" && this.#droppedManifest === absolute(body?.path);
        if (dropped) this.#droppedManifest = null;
        const at = dropped ? await allowedFile(absolute(body.path), this.roots) : await this.manifestAsked(body?.path);
        const manifest = at ? await readManifest(at) : null;
        if (url.pathname === "/api/manifest") return { text: manifest?.text ?? null };
        if (manifest) this.#libraries.add(at);
        return { library: manifest ? await openManifest(this.core, this.roots, at, manifest, { dropped }) : null };
      }
      case "POST /api/library-folder": {
        const dir = await this.folderAsked(body?.dir);
        const manifests = await manifestsIn(dir);
        for (const { path: at } of manifests) {
          const real = await canonical(absolute(at));
          if (real && below(real, dir)) this.#manifests.set(absolute(at), real);
        }
        return { root: pagePath(dir), manifests };
      }
      case "POST /api/folder": {
        const dir = await this.folderAsked(body?.dir);
        const listing = await includeFolder(this.core, dir);
        if (this.#chosenFolders.has(dir)) await this.roots.allowChosen(dir);
        return listing;
      }
      case "GET /api/path": {
        const at = param("dir");
        const deep = param("subfolders") === "1";
        const values = this.settingsValues();
        if (!paths(values["search-paths"]).includes(at) || (deep && !paths(values["search-paths-subfolders"]).includes(at))) {
          throw new Refused("only a PATH folder is listed, with subfolders if it was added with them");
        }
        const asked = absolute(at);
        const dir = await folder(asked, this.roots);
        if (dir !== asked && !this.configuredPaths.includes(asked)) throw new Refused("the PATH folder moved; choose it again");
        const granted = this.configuredPaths.includes(asked) || paths(this.settings.values()[PATH_GRANTS]).includes(at);
        if (!granted) await this.agentPath(at, "folder");
        const listing = await pathListing(this.core, dir, deep);
        if (granted) await this.roots.allowChosen(dir);
        return listing;
      }
      case "POST /api/save":
        return this.save(body?.entry, body?.files, body?.overwrite, body?.encoding);
      case "GET /api/comment-names": {
        const entries = await commentEntries(absolute(param("dir")), this.roots);
        return { names: entries.map(([name]) => name), caseless };
      }
      case "POST /api/comment-file": {
        const format = body?.format;
        if (format != null && typeof format !== "string") throw new Refused("which netlist format?");
        const confirmed = await confirmsComment(absolute(body?.candidate), absolute(body?.source), format, this.roots, this.core);
        return { confirmed };
      }
      case "POST /api/create":
        return this.createCommentFile(body);
      case "POST /api/save-as":
        if (typeof body?.text !== "string") throw new Refused("Save As needs the text of the netlist");
        return this.saveAs(body);
      case "POST /api/write":
        return this.writeOutput(param("to"), bytes, param("overwrite") === "1");
      case "POST /api/save-solved":
        return this.saveSolved(body);
      case "POST /api/project-folder": {
        const project = this.#project;
        if (!project || project.root !== absolute(body?.dir)) throw new Refused("choose the folder to open the project in");
        await project.checkRoot();
        return { dir: pagePath(project.root), project: project.token };
      }
      case "POST /api/project-existing":
        return this.#write(() => this.projectFor(body?.project).plan(body?.paths));
      case "POST /api/project-file":
        return this.#write(async () => {
          const project = this.projectFor(param("project"));
          try {
            const result = await project.write(param("path"), outputBytes(bytes), param("overwrite") === "1");
            if (result.complete) {
              await project.checkRoot();
              await this.roots.allowManifest([project.root], []);
              if (this.#project === project) this.#project = null;
            }
            await this.watcher.wrote(absolute(result.path));
            return { path: result.path };
          } catch (error) {
            if (this.#project === project) this.#project = null;
            throw error;
          }
        });
      case "GET /api/public-packages":
        return bundledInfo(await this.bundledRoot);
      case "POST /api/watch-folders":
        return this.watchCommentFolder(body);
      case "GET /api/changes": {
        await this.watcher.poll();
        const since = Number.parseInt(param("since") ?? "0", 10);
        const changes = this.watcher.since(Number.isFinite(since) ? since : 0, param("page") ?? undefined);
        return { ...changes, changed: changes.changed.map((p) => pagePath(p)) };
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
    let p;
    try {
      p = absolute(asked);
    } catch (e) {
      return { status: 403, why: e.message };
    }
    // a file of the public packages bundled with the extension is read as one of an allowed folder is; it is never written
    const root = await this.bundledRoot;
    let real = root ? await canonical(p) : null;
    const bundled = real && below(real, root);
    if (!bundled) {
      try {
        real = await this.roots.check(p, true);
      } catch (e) {
        return { status: 403, why: e.message };
      }
    }
    let bytes, stamp;
    try {
      ({ bytes, stamp } = await readRegular(real));
    } catch (e) {
      return { status: e.code === "EFBIG" ? 413 : 404, why: `${real}: ${e.message}` };
    }
    this.#read.set(path.normalize(p), { file: real, writable: !bundled, encoding: fileEncoding(bytes), stamp: { dev: stamp.dev, ino: stamp.ino } });
    await this.watcher.watch(real, stamp);
    return { bytes: byteBuffer(bytes), path: pagePath(real) };
  }
}

/** An ArrayBuffer of its own, which a message carries as it is. */
const byteBuffer = (bytes) => bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);

function absolute(text) {
  if (typeof text !== "string") throw new Refused("which path?");
  const p = machinePath(text);
  if (!path.isAbsolute(p) || (process.platform === "win32" && (path.parse(p).root.length < 3
    || p.slice(path.parse(p).root.length).includes(":")))) throw new Refused("the path is not an absolute file-system path");
  return path.normalize(p);
}

/** Resolve document-relative paths the same way for native and page saves. */
export function located(entry, asked) {
  const file = machinePath(asked);
  return path.normalize(path.isAbsolute(file) ? absolute(asked) : path.resolve(path.dirname(absolute(entry)), file));
}
