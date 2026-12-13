// Capture file identities and editor text before awaiting a picker or reading any files.
import { isCommentFile, sourcesOf } from "./comment-names.js";
import { sourcePath } from "./source-path.js";
import { manifestPath, unitOf } from "./units.js";
import { entrySource, workspaceId } from "./visit-source.js";

const isPoolPath = path => /^\/?<pool>(?=\/)/.test(path);
const canonical = path => path.replace(/^\/?<pool>(?=\/)/, "");
const temporaryPath = source => `<temporary>/${source.name || "clipboard.sp"}`;
const ownerSource = item => entrySource(item?.owner ?? item?.source);
const itemWorkspace = item => workspaceId(ownerSource(item));

/** Collect every canonical path owned by the current source's workspace, document, or external manifest. */
function currentOwnedPaths(items, source, document, sourceOwner = null) {
  const owned = new Set();
  for (const root of [entrySource(source), entrySource(sourceOwner)]) {
    if (!root) continue;
    if (root.files) for (const path of root.files.keys()) owned.add(canonical(path));
    if (root.path && !root.temporary) owned.add(canonical(root.path));
    if (root.external?.files) for (const path of Object.keys(root.external.files)) owned.add(canonical(path));
  }
  if (document) for (const [index, file] of document.files.entries()) {
    if (index === 0 && source?.temporary) continue;
    const full = sourcePath(document, file);
    if (!isPoolPath(full)) owned.add(canonical(full));
  }
  for (const item of items) {
    owned.add(canonical(item.path));
    const owner = ownerSource(item);
    if (owner?.path && !owner.temporary) owned.add(canonical(owner.path));
    if (owner?.files) for (const path of owner.files.keys()) owned.add(canonical(path));
    if (item.source?.files) for (const path of item.source.files.keys()) owned.add(canonical(path));
  }
  return owned;
}

/** Whether `item` belongs to the same library instance or in-memory workspace as `source`. */
function isCurrentItem(item, currentUnit, currentWorkspaces, currentEntries) {
  const owner = ownerSource(item);
  const itemUnit = unitOf(owner) ?? unitOf(item.source);
  const ownerWs = workspaceId(owner);
  const rowWs = workspaceId(item.source);
  const sameWs = (ownerWs !== null && currentWorkspaces.has(ownerWs)) || (rowWs !== null && currentWorkspaces.has(rowWs));
  if (currentUnit) {
    if (itemUnit) return itemUnit.library === currentUnit.library;
    return sameWs;
  }
  if (itemUnit) return sameWs;
  return sameWs || currentEntries.has(owner) || currentEntries.has(entrySource(item.source));
}

/**
 * Partition Library items for exporting `source`: current-collection items win path conflicts,
 * unrelated format-2 libraries, conflicting other opened collections and sidecars bound to or
 * targeting another netlist are excluded, and explicitly included non-conflicting dependencies are
 * kept in their original pool order. Throws when two non-current items conflict on the same
 * canonical path with no current-collection owner to decide between them.
 */
export function selectProjectItems(items, source, document = null, sourceOwner = null) {
  if (!source) return { current: [], other: items.slice(), selected: items.slice() };
  const entry = entrySource(source);
  const ownerEntry = entrySource(sourceOwner);
  const currentUnit = unitOf(source) ?? unitOf(ownerEntry);
  const currentWorkspaces = new Set([workspaceId(entry), workspaceId(ownerEntry)].filter(id => id !== null));
  const currentEntries = new Set([entry, ownerEntry].filter(Boolean));
  const current = [];
  const candidates = [];
  for (const item of items) {
    if (isCurrentItem(item, currentUnit, currentWorkspaces, currentEntries)) {
      current.push(item);
      continue;
    }
    const owner = ownerSource(item);
    // Never pull files from another format-2 library manifest into the current project archive.
    if (unitOf(owner) || unitOf(item.source)) continue;
    candidates.push(item);
  }
  const ownedPaths = currentOwnedPaths(current, source, document, ownerEntry);
  const other = [];
  const seenOther = new Map();
  for (const item of candidates) {
    const path = canonical(item.path);
    const owner = ownerSource(item);
    const ownFiles = item.source?.files;
    const ownerFiles = owner?.files;
    const hasOwner = !!owner && owner !== entrySource(item.source);
    const comment = isCommentFile(path);
    const groupCollides = () => ownedPaths.has(path)
      || (owner?.path && !owner.temporary && ownedPaths.has(canonical(owner.path)))
      || (ownFiles && [...ownFiles.keys()].some(p => ownedPaths.has(canonical(p))))
      || (ownerFiles && [...ownerFiles.keys()].some(p => ownedPaths.has(canonical(p))));
    const commentTargetsCurrent = () => comment && sourcesOf(path).some(s => ownedPaths.has(canonical(s.source)));

    if (item.opened || hasOwner) {
      // Another opened workspace or a sidecar owned by another netlist collides as a whole group
      // so companion files and A's review sidecars never bleed into or re-bind to a same-named B.
      if (groupCollides() || commentTargetsCurrent()) continue;
    } else if (ownedPaths.has(path) || commentTargetsCurrent()) {
      // An explicitly included file conflicts with a path owned by the current collection, or an
      // unbound comment file would silently attach to a netlist owned by the current collection.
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
  const kept = new Set([...current, ...other]);
  const selected = items.filter(item => kept.has(item));
  return { current, other, selected };
}

/** Paths in `files` needed for the integrity of a format-2 library unit (manifest, transitive bound units/symbols, library packages). */
function libraryRequiredPaths(unit, files) {
  const required = new Set();
  const bound = new Set();
  const library = unit?.library;
  if (!library) return { required, bound };
  if (library.name) {
    const manifest = canonical(manifestPath(library));
    if (files.has(manifest)) required.add(manifest);
  }
  const visited = new Set();
  const stack = [unit.id];
  while (stack.length) {
    const cur = stack.pop();
    if (!cur || visited.has(cur)) continue;
    visited.add(cur);
    const meta = library.units?.get(cur);
    for (const path of library.boundFiles?.(cur) ?? []) {
      const canon = canonical(path);
      if (files.has(canon)) {
        required.add(canon);
        bound.add(canon);
      }
    }
    for (const use of meta?.uses ?? []) {
      if (use?.unit && !visited.has(use.unit)) stack.push(use.unit);
    }
  }
  const pkgDirs = (library.request?.(unit.id)?.package_dirs ?? [])
    .map(canonical)
    .filter(d => !d.startsWith("/<") && !d.startsWith("<"));
  if (pkgDirs.length) {
    for (const path of files.keys()) {
      if (/\.rnl$/i.test(path) && pkgDirs.some(d => path.startsWith(`${d}/`) && path.slice(d.length + 1).split("/").length <= 2)) {
        required.add(path);
      }
    }
  }
  return { required, bound };
}

/**
 * Single-pass project export collection: selects legal Library items in original pool order and
 * builds lazy archive entries with exact raw bytes, edits, ownership metadata (`required` and
 * `requires` by canonical path) and conflict checks.
 */
export function prepareProjectFiles({ items, temporary, sourceOwner = null }, source, document, editedText, otherEdits = {}, readPath = null) {
  const files = new Map(), folders = new Set(), raw = new Set(), currentRaw = new Set();
  const owners = new Map(); // canonical path -> { ownerPath, files } for comment -> netlist links
  const add = (path, read, { original = false, owned = false, required = false } = {}) => {
    path = canonical(path);
    const prev = files.get(path);
    files.set(path, { path, read, required: Boolean(required || prev?.required) });
    if (original) raw.add(path); else raw.delete(path);
    if (original && owned) currentRaw.add(path); else currentRaw.delete(path);
  };
  const markRequired = (path) => {
    if (!path) return;
    const existing = files.get(canonical(path));
    if (existing) existing.required = true;
  };
  const currentWs = workspaceId(source);
  const addItems = (list, forceOwned) => {
    for (const item of list) {
      const rowSource = item.source;
      const owned = forceOwned || !source || (currentWs === null && itemWorkspace(item) === null);
      if (rowSource?.files && !folders.has(rowSource.files)) {
        folders.add(rowSource.files);
        for (const [path, read] of rowSource.files) add(path, read, { original: true, owned, required: false });
      }
    }
    // A root re-opened with newer bytes wins over old companion snapshots held by another root.
    for (const item of list) {
      const rowSource = item.source;
      const owned = forceOwned || !source || (currentWs === null && itemWorkspace(item) === null);
      const path = canonical(item.path);
      if (isCommentFile(path)) {
        const owner = ownerSource(item);
        const ownerPath = owner && owner !== entrySource(rowSource) && owner.path ? canonical(owner.path) : null;
        owners.set(path, { ownerPath, files: owner?.files ?? rowSource?.files ?? null });
      }
      if (rowSource?.text !== undefined) {
        const text = rowSource.text;
        add(path, () => text, { original: false, owned, required: false });
      } else {
        const original = rowSource?.files?.get(item.path);
        const fromDisk = !original && !item.read && readPath ? () => readPath(item.path) : null;
        add(path, original || item.read || fromDisk, { original: !!(original || fromDisk), owned, required: false });
      }
    }
  };
  const { current, other, selected } = selectProjectItems(items, source, document, sourceOwner);
  addItems(other, false);
  const entry = entrySource(source);
  const ownerEntry = entrySource(sourceOwner);
  for (const root of [ownerEntry, entry]) {
    if (root?.files && !folders.has(root.files)) {
      folders.add(root.files);
      for (const [path, read] of root.files) add(path, read, { original: true, owned: true, required: false });
    }
  }
  addItems(current, true);
  if (entry && !source?.temporary && entry.text !== undefined) {
    const text = entry.text;
    add(entry.path || `/${entry.name}`, () => text, { original: false, owned: true, required: true });
  }
  if (temporary) {
    const text = temporary.text;
    add(temporaryPath(temporary), () => text, { original: false, owned: false, required: Boolean(source?.temporary) });
  }
  const docReferenced = [];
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
      if (index > 0 && !canon.startsWith("<bundled>")) docReferenced.push(canon);
      // The displayed document may already have applied edits, and URL includes may be offline.
      // Other library files retain their original bytes, including encoding/BOM, only when the
      // raw reader belongs to the current project (or an authoritative pool file read via <pool>/).
      const hasOwnRaw = isPoolPath(path) ? raw.has(canon) : currentRaw.has(canon);
      if (!hasOwnRaw || text !== file.text || Object.hasOwn(otherEdits, file.path)) {
        add(path, () => text, { original: false, owned: true, required: true });
      } else {
        markRequired(canon);
      }
    }
  }
  // Apply can remove an include without discarding its unsaved buffer. Export its edits too,
  // provided that the file still belongs to this Library snapshot.
  const present = new Set(document?.files.map(file => file.path));
  if (document) for (const [path, text] of Object.entries(otherEdits)) {
    if (present.has(path)) continue;
    const full = sourcePath(document, { path });
    if (files.has(canonical(full))) add(full, () => text, { original: false, owned: true, required: false });
  }
  // Mark entry, active view, paired comment owner (when viewing a comment file), and format-2 library integrity files required.
  const entryCanon = document?.files?.[0]
    ? (source?.temporary ? temporaryPath(source) : canonical(sourcePath(document, document.files[0])))
    : (source?.temporary ? temporaryPath(source) : (entry?.path ? canonical(entry.path) : (entry?.name ? canonical(`/${entry.name}`) : null)));
  markRequired(entryCanon);
  if (source?.view) markRequired(source.view);
  if (ownerEntry && ownerEntry !== entry && ownerEntry.path) {
    const ownerPath = canonical(ownerEntry.path);
    markRequired(ownerPath);
    if (entryCanon && isCommentFile(entryCanon) && !owners.has(entryCanon)) {
      owners.set(entryCanon, { ownerPath, files: ownerEntry.files ?? null });
    }
  }
  const currentUnit = unitOf(source) ?? unitOf(ownerEntry);
  const libInfo = libraryRequiredPaths(currentUnit, files);
  for (const path of libInfo.required) markRequired(path);
  // Annotate dependent links (`requires`, in canonical workspace paths; project.js maps them to final archive names).
  for (const file of files.values()) {
    const deps = new Set();
    if (entryCanon && file.path === entryCanon) {
      for (const dep of docReferenced) {
        if (dep === file.path) continue;
        if (!files.has(dep)) throw new Error(`Missing project dependency ${dep}.`);
        deps.add(dep);
      }
      for (const dep of libInfo.bound) {
        if (dep === file.path) continue;
        if (!files.has(dep)) throw new Error(`Missing project dependency ${dep}.`);
        deps.add(dep);
      }
    }
    if (isCommentFile(file.path)) {
      const info = owners.get(file.path);
      if (info?.ownerPath) {
        if (info.ownerPath !== file.path) {
          if (files.has(info.ownerPath)) deps.add(info.ownerPath);
          else if (file.required) throw new Error(`Missing project dependency ${info.ownerPath}.`);
        }
      } else {
        for (const cand of sourcesOf(file.path)) {
          const target = canonical(cand.source);
          if (target !== file.path && files.has(target) && (!info?.files || info.files.has(target))) {
            deps.add(target);
            break;
          }
        }
      }
    }
    if (deps.size) file.requires = [...deps];
  }
  return { items: selected, files: [...files.values()] };
}

/**
 * Lazy archive entries. Folder selections retain unreferenced files; loaded URL includes are local
 * snapshots. `readPath` reads a file that its item gives no reader for, such as one on the desktop's disk: its bytes
 * as they are, which an unedited file is archived as (its encoding and line ends kept).
 */
export function libraryFiles(snapshot, source, document, editedText, otherEdits = {}, readPath = null) {
  return prepareProjectFiles(snapshot, source, document, editedText, otherEdits, readPath).files;
}
