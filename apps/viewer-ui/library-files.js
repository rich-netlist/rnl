// Capture file identities and editor text before awaiting a picker or reading any files.
import { sourcePath } from "./source-path.js";
import { unitOf } from "./units.js";
import { entrySource, workspaceId } from "./visit-source.js";

const canonical = path => path.replace(/^\/?<pool>(?=\/)/, "");
const temporaryPath = source => `<temporary>/${source.name || "clipboard.sp"}`;
const itemWorkspace = item => workspaceId(item?.source);

/** Collect every canonical path owned by the current source's workspace, document, or external manifest. */
function currentOwnedPaths(items, source, document) {
  const owned = new Set();
  const entry = entrySource(source);
  if (entry?.files) for (const path of entry.files.keys()) owned.add(canonical(path));
  if (entry?.path && !source?.temporary) owned.add(canonical(entry.path));
  if (entry?.external?.files) for (const path of Object.keys(entry.external.files)) owned.add(canonical(path));
  if (document) for (const [index, file] of document.files.entries()) {
    if (index === 0 && source?.temporary) continue;
    const full = sourcePath(document, file);
    if (!full.startsWith("/<pool>/")) owned.add(canonical(full));
  }
  for (const item of items) {
    owned.add(canonical(item.path));
    if (item.source?.files) for (const path of item.source.files.keys()) owned.add(canonical(path));
  }
  return owned;
}

/** Whether `item` belongs to the same library instance or in-memory workspace as `source`. */
function isCurrentItem(item, source, currentUnit, currentWs) {
  const entry = entrySource(source);
  const itemUnit = unitOf(item.source);
  const itemWs = itemWorkspace(item);
  if (currentUnit) {
    if (itemUnit) return itemUnit.library === currentUnit.library;
    return currentWs !== null && itemWs === currentWs;
  }
  if (itemUnit) return currentWs !== null && itemWs === currentWs;
  return (currentWs !== null && itemWs === currentWs) || (!!entry && entrySource(item.source) === entry);
}

/**
 * Partition Library items for exporting `source`: current-collection items win path conflicts,
 * unrelated format-2 libraries and conflicting other opened collections are excluded, and
 * explicitly included non-conflicting dependencies are kept. Throws when two non-current items
 * conflict on the same canonical path with no current-collection owner to decide between them.
 */
export function selectProjectItems(items, source, document = null) {
  if (!source) return { current: [], other: items.slice(), selected: items.slice() };
  const currentUnit = unitOf(source);
  const currentWs = workspaceId(source);
  const current = [];
  const candidates = [];
  for (const item of items) {
    if (isCurrentItem(item, source, currentUnit, currentWs)) {
      current.push(item);
      continue;
    }
    // Never pull files from another format-2 library manifest into the current project archive.
    if (unitOf(item.source)) continue;
    candidates.push(item);
  }
  const ownedPaths = currentOwnedPaths(current, source, document);
  const other = [];
  const seenOther = new Map();
  for (const item of candidates) {
    const path = canonical(item.path);
    const files = item.source?.files;
    // Another opened workspace/folder whose paths collide with the current collection belongs to a
    // different project (e.g. two folders with the same name); exclude its entire collection so
    // non-colliding sibling files from that other project do not leak into the archive.
    if (item.opened) {
      const collides = ownedPaths.has(path) || (files && [...files.keys()].some(p => ownedPaths.has(canonical(p))));
      if (collides) continue;
    } else if (ownedPaths.has(path)) {
      // An explicitly included file conflicts with a path owned by the current collection: let the
      // current collection supply that path while keeping other explicitly included dependencies.
      continue;
    }
    const prev = seenOther.get(path);
    if (prev && prev.source !== item.source) {
      const prevWs = itemWorkspace(prev), nextWs = itemWorkspace(item);
      if (prevWs === null || nextWs === null || prevWs !== nextWs) {
        throw new Error(`Conflicting library files at ${path}.`);
      }
    }
    seenOther.set(path, item);
    other.push(item);
  }
  return { current, other, selected: [...current, ...other] };
}

/**
 * Lazy archive entries. Folder selections retain unreferenced files; loaded URL includes are local
 * snapshots. `readPath` reads a file that its item gives no reader for, such as one on the desktop's disk: its bytes
 * as they are, which an unedited file is archived as (its encoding and line ends kept).
 */
export function libraryFiles({ items, temporary }, source, document, editedText, otherEdits = {}, readPath = null) {
  const files = new Map(), folders = new Set(), raw = new Set(), currentRaw = new Set();
  const add = (path, read, original = false, owned = false) => {
    path = canonical(path);
    files.set(path, { path, read });
    if (original) raw.add(path); else raw.delete(path);
    if (original && owned) currentRaw.add(path); else currentRaw.delete(path);
  };
  const currentWs = workspaceId(source);
  const addItems = (list, forceOwned) => {
    for (const item of list) {
      const owner = item.source;
      const owned = forceOwned || !source || (currentWs === null && itemWorkspace(item) === null);
      if (owner?.files && !folders.has(owner.files)) {
        folders.add(owner.files);
        for (const [path, read] of owner.files) add(path, read, true, owned);
      }
    }
    // A root re-opened with newer bytes wins over old companion snapshots held by another root.
    for (const item of list) {
      const owner = item.source;
      const owned = forceOwned || !source || (currentWs === null && itemWorkspace(item) === null);
      if (owner?.text !== undefined) {
        const text = owner.text;
        add(item.path, () => text, false, owned);
      } else {
        const original = owner?.files?.get(item.path);
        const fromDisk = !original && !item.read && readPath ? () => readPath(item.path) : null;
        add(item.path, original || item.read || fromDisk, !!(original || fromDisk), owned);
      }
    }
  };
  const { current, other } = selectProjectItems(items, source, document);
  addItems(other, false);
  const entry = entrySource(source);
  if (entry?.files && !folders.has(entry.files)) {
    folders.add(entry.files);
    for (const [path, read] of entry.files) add(path, read, true, true);
  }
  addItems(current, true);
  if (entry && !source?.temporary && entry.text !== undefined) {
    const text = entry.text;
    add(entry.path || `/${entry.name}`, () => text, false, true);
  }
  if (temporary) {
    const text = temporary.text;
    add(temporaryPath(temporary), () => text, false, false);
  }
  if (document) {
    const docPaths = new Map();
    for (const [index, file] of document.files.entries()) {
      const path = index === 0 && source?.temporary ? temporaryPath(source) : sourcePath(document, file);
      const canon = canonical(path);
      const text = editedText(file.path) ?? file.text;
      if (docPaths.has(canon) && docPaths.get(canon) !== text) {
        throw new Error(`Conflicting document files at ${canon}.`);
      }
      docPaths.set(canon, text);
      // The displayed document may already have applied edits, and URL includes may be offline.
      // Other library files retain their original bytes, including encoding/BOM, only when the
      // raw reader belongs to the current project (never a conflicting foreign workspace).
      const hasOwnRaw = path.startsWith("/<pool>/") ? raw.has(canon) : currentRaw.has(canon);
      if (!hasOwnRaw || text !== file.text || Object.hasOwn(otherEdits, file.path)) add(path, () => text, false, true);
    }
  }
  // Apply can remove an include without discarding its unsaved buffer. Export its edits too,
  // provided that the file still belongs to this Library snapshot.
  const present = new Set(document?.files.map(file => file.path));
  if (document) for (const [path, text] of Object.entries(otherEdits)) {
    if (present.has(path)) continue;
    const full = sourcePath(document, { path });
    if (files.has(canonical(full))) add(full, () => text, false, true);
  }
  return [...files.values()];
}
