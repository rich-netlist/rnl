// The page owns rendering and undo. Keep the latest draft in memory and prepare a separate
// write snapshot with the retained page, including for Save All in a background tab.

import path from "node:path";
import { located } from "./host.mjs";
import { pagePath } from "./paths.mjs";
import { MAX_FILE } from "./roots.mjs";

const lf = (text) => text.replace(/\r\n?/g, "\n");

// The page may still be typing against the previous disk version until it receives the save acknowledgement.
function afterSave(files, savedFiles, restored = []) {
  const saved = new Map(savedFiles.map((file) => [file.path, file]));
  const current = files.concat(restored.filter((file) => saved.has(file.path)));
  return current.flatMap((file) => {
    const written = saved.get(file.path);
    if (!written) return [file];
    // A dependency added at save time is not a new user edit. Keep any later typing.
    if (file.text === written.text || file.text === written.before) return [];
    return [{ ...file, read: lf(written.text) }];
  });
}

function snapshotOf(entry, files, copy, revision) {
  const total = files.reduce((size, file) => size + file.text.length + file.read.length, copy?.text?.length ?? 0);
  return { entry, files, copy, revision, tooLarge: total > MAX_FILE };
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
  sync({ entry, files, copy = null, restored = [], version, revision }) {
    if (!Number.isSafeInteger(version) || version < this.#pageVersion || version > this.version
      || !Array.isArray(files) || !Array.isArray(restored) || files.length + restored.length > 2000) return;
    if (entry !== null && (typeof entry !== "string" || !entry || entry.startsWith("<"))) return;
    if ((files.length || restored.length) && (entry === null || copy !== null)) return;
    if (copy !== null && ((copy.text !== null && typeof copy.text !== "string") || typeof copy.editedIncludes !== "boolean")) return;
    for (const file of files) {
      if (!file || [file.path, file.name, file.text, file.read].some((value) => typeof value !== "string")) return;
      if (file.path.startsWith("<") || file.before !== undefined) return;
    }
    const current = new Map(files.map((file) => [file.path, file]));
    for (const file of restored) {
      if (!file || [file.path, file.name, file.text].some((value) => typeof value !== "string")
          || file.path.startsWith("<") || file.before !== undefined || current.has(file.path)) return;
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
    this.snapshot = snapshotOf(entry, files, copy, revision);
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

  async #prepared(snapshot, saveAs, token) {
    const { entry, files, copy } = snapshot;
    const result = await this.prepareSave(entry, files, saveAs, token, snapshot.revision);
    if (token?.isCancellationRequested) throw new Error(this.translate("Save was cancelled."));
    const invalid = () => {
      throw new Error(this.translate("The viewer could not prepare the netlist. Open its tab and try saving again."));
    };
    if (!Array.isArray(result) || result.length !== (saveAs ? 1 : files.length)) invalid();
    // Never accept a new write target or a replacement conflict baseline from a reply.
    return result.map((file, i) => {
      const draft = files[i];
      if (typeof file?.text !== "string" || typeof file.path !== "string") invalid();
      const original = file.before ?? file.text;
      if (draft && (file.path !== draft.path || file.read !== draft.read || original !== draft.text)) invalid();
      if (copy && original !== copy.text) invalid();
      if (file.before !== undefined && typeof file.before !== "string") invalid();
      if (!copy && (saveAs || file.before !== undefined) && (!entry || located(entry, file.path) !== located(entry, entry))) invalid();
      if (saveAs) return file;
      return file.before === undefined ? draft : { ...draft, text: file.text, before: file.before };
    });
  }

  async save(confirm, token) {
    const snapshot = this.snapshot;
    if (!snapshot.files.length) return;
    if (this.#saving) throw new Error(this.translate("The netlist is already being saved."));
    if (snapshot.tooLarge) throw new Error(this.translate("The edited files are too large to save together."));
    this.#saving = { entry: snapshot.entry, paths: snapshot.files.map((file) => file.path), clean: [] };
    try {
      if (token?.isCancellationRequested) throw new Error(this.translate("Save was cancelled."));
      const files = this.prepareSave ? await this.#prepared(snapshot, false, token) : snapshot.files;
      const pendingSize = this.#updates.flatMap((event) => event.saved ?? []).concat(files)
        .reduce((size, file) => size + file.text.length + file.read.length + (file.before?.length ?? 0), 0);
      if (this.#updates.length >= 16 || pendingSize > MAX_FILE) {
        throw new Error(this.translate("Open the RNL Viewer tab to synchronize its recent saves."));
      }
      const result = await this.host.save(snapshot.entry, files);
      if (result.changed.length) {
        if (!await confirm(result.changed) || token?.isCancellationRequested) throw new Error(this.translate("Save was cancelled."));
        await this.host.save(snapshot.entry, files, true);
      }
      // Typing may have continued while the save ran. Bring the later edits' disk baseline forward, too.
      const current = this.snapshot;
      if (current.entry === snapshot.entry && !current.copy) {
        this.snapshot = snapshotOf(current.entry, afterSave(current.files, files, this.#saving.clean), null, current.revision);
      }
      this.#update({ saved: files, entry: snapshot.entry });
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
    const text = this.prepareSave
      ? (await this.#prepared(this.snapshot, true, token))[0].text
      : copy ? copy.text : main?.text;
    if (text?.length > MAX_FILE) throw new Error(this.translate("The edited files are too large to save together."));
    await this.host.saveAs({ source: copy ? entry : source, text, overwrite: true }, to);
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
