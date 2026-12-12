// The VS Code custom document's pending edits. The page owns rendering and undo; the host keeps
// the latest save snapshot in memory so Save All also works with a suspended webview.

import path from "node:path";
import { located } from "./host.mjs";
import { pagePath } from "./paths.mjs";
import { MAX_FILE } from "./roots.mjs";

const lf = (text) => text.replace(/\r\n?/g, "\n");

// The page may still be typing against the previous disk version until it receives the save acknowledgement.
function afterSave(files, savedFiles, restored = []) {
  const saved = new Map(savedFiles.map((file) => [file.path, file.text]));
  const current = files.concat(restored.filter((file) => saved.has(file.path)));
  return current.flatMap((file) => {
    const text = saved.get(file.path);
    if (text === undefined) return [file];
    return text === file.text ? [] : [{ ...file, read: lf(text) }];
  });
}

function snapshotOf(entry, files, copy) {
  const total = files.reduce((size, file) => size + file.text.length + file.read.length, copy?.text?.length ?? 0);
  return { entry, files, copy, tooLarge: total > MAX_FILE };
}

export class ViewerDocument {
  snapshot = { entry: null, files: [], copy: null };
  version = 0;
  #updates = [];
  #pageVersion = 0;
  #saving = null;

  constructor(uri, notify, clearDirty, translate = (message) => message) {
    this.uri = uri;
    this.notify = notify;
    this.clearDirty = clearDirty;
    this.translate = translate;
  }

  dispose() {
    this.snapshot = { entry: null, files: [], copy: null };
    this.#updates = [];
    this.host = undefined;
  }

  /** The page sends a new snapshot whenever the text to save changes, including a manual undo to clean. */
  sync({ entry, files, copy = null, restored = [], version }) {
    if (!Number.isSafeInteger(version) || version < this.#pageVersion || version > this.version
      || !Array.isArray(files) || !Array.isArray(restored) || files.length + restored.length > 2000) return;
    if (entry !== null && (typeof entry !== "string" || !entry || entry.startsWith("<"))) return;
    if ((files.length || restored.length) && (entry === null || copy !== null)) return;
    if (copy !== null && ((copy.text !== null && typeof copy.text !== "string") || typeof copy.editedIncludes !== "boolean")) return;
    for (const file of files) {
      if (!file || [file.path, file.name, file.text, file.read].some((value) => typeof value !== "string")) return;
      if (file.path.startsWith("<")) return;
    }
    const current = new Map(files.map((file) => [file.path, file]));
    for (const file of restored) {
      if (!file || [file.path, file.name, file.text].some((value) => typeof value !== "string")
        || file.path.startsWith("<") || current.has(file.path)) return;
      current.set(file.path, file);
    }
    if (version < this.version) {
      const pending = this.#updates.filter((event) => event.version > version);
      if (pending.length !== this.version - version || pending.some((event) => event.revert)) return;
      // Compare only to the most recent save of each path, even if the new edit undoes a later save.
      files = afterSave(files, pending.flatMap((event) => event.entry === entry ? event.saved : []), restored);
    }
    if (this.#saving) {
      // A path that looks clean against an earlier save may differ from the write in flight.
      for (const file of files) current.delete(file.path);
      this.#saving.clean = this.#saving.entry === entry
        ? this.#saving.paths.flatMap((path) => current.get(path) ?? []) : [];
    }
    this.#pageVersion = version;
    const old = this.snapshot;
    this.snapshot = snapshotOf(entry, files, copy);
    if (files.length) this.notify(this);
    else if (old.files.length && !this.#saving) this.clearDirty(this);
  }

  /** The page may drop restored text when no write or acknowledgement needs it. */
  get idle() {
    return !this.#saving && !this.#updates.length;
  }

  /** A suspended webview receives the events when it asks for disk changes on resuming. */
  updates(since) {
    if (!Number.isSafeInteger(since) || since < 0 || since > this.version) return [];
    this.#updates = this.#updates.filter((event) => event.version > since);
    return this.#updates;
  }

  #update(event) {
    this.#updates.push({ version: ++this.version, ...event });
  }

  async save(confirm, token) {
    const snapshot = this.snapshot;
    if (!snapshot.files.length) return;
    if (this.#saving) throw new Error(this.translate("The netlist is already being saved."));
    if (snapshot.tooLarge) throw new Error(this.translate("The edited files are too large to save together."));
    const savedFiles = snapshot.files.map(({ path, text }) => ({ path, text }));
    const pendingSize = this.#updates.flatMap((event) => event.saved ?? []).concat(savedFiles)
      .reduce((size, file) => size + file.text.length, 0);
    if (this.#updates.length >= 16 || pendingSize > MAX_FILE) {
      throw new Error(this.translate("Open the RNL Viewer tab to synchronize its recent saves."));
    }
    this.#saving = { entry: snapshot.entry, paths: savedFiles.map((file) => file.path), clean: [] };
    try {
      if (token?.isCancellationRequested) throw new Error(this.translate("Save was cancelled."));
      const result = await this.host.save(snapshot.entry, snapshot.files);
      if (result.changed.length) {
        if (!await confirm(result.changed) || token?.isCancellationRequested) throw new Error(this.translate("Save was cancelled."));
        await this.host.save(snapshot.entry, snapshot.files, true);
      }
      // Typing may have continued while the save ran. Bring the later edits' disk baseline forward, too.
      const current = this.snapshot;
      if (current.entry === snapshot.entry && !current.copy) {
        this.snapshot = snapshotOf(current.entry, afterSave(current.files, savedFiles, this.#saving.clean), null);
      }
      this.#update({ saved: savedFiles, entry: snapshot.entry });
      if (this.snapshot.files.length > 0) {
        // VS Code clears the dirty state after saveCustomDocument resolves.
        setTimeout(() => { if (this.host && this.snapshot.files.length > 0) this.notify(this); }, 0);
      }
    } finally {
      this.#saving = null;
    }
  }

  async saveAs(to, token) {
    if (this.#saving) throw new Error(this.translate("The netlist is already being saved."));
    if (token?.isCancellationRequested) throw new Error(this.translate("Save As was cancelled."));
    const { entry, files, copy, tooLarge } = this.snapshot;
    if (tooLarge) throw new Error(this.translate("The edited files are too large to save together."));
    if (copy?.text === null) throw new Error(this.translate("No netlist is available to save."));
    const source = entry ?? pagePath(this.host.initial);
    const at = located(source, source);
    const main = files.find((file) => located(source, file.path) === at);
    if (copy?.editedIncludes || files.some((file) => file !== main)) {
      throw new Error(this.translate("Save the changes to included files before using Save As."));
    }
    if (path.normalize(to) === at) throw new Error(this.translate("Use Save to write changes to the same file."));
    await this.host.saveAs({ source: copy ? entry : source, text: copy ? copy.text : main?.text, overwrite: true }, to);
  }

  revert() {
    if (this.#saving) throw new Error(this.translate("Wait for the current save before reverting the netlist."));
    if (this.snapshot.files.length) this.snapshot = { entry: this.snapshot.entry, files: [], copy: null };
    this.#updates = [];
    this.#update({ revert: true });
  }

  async backup() {
    throw new Error(this.translate("RNL Viewer keeps no backups of unsaved changes; save first."));
  }
}
