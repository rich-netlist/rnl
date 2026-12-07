// File > Open Library Folder: a library read in place (units.js), from a folder the user chooses, opened on one of the
// units it offers. The manifest is a JSON file of format 2 in the folder; with several, the user picks one.

import { m } from "./i18n.js";
import { choose, inform, modal } from "./dialog.js";
import { showLevel } from "./manifest-bar.js";
import { isLoading, openSource } from "./open.js";
import { shell } from "./shell.js";
import { libraryOf, unitSource } from "./units.js";

/** The most bytes of a JSON file of the folder looked at for a manifest: a library's manifest is at most this. */
const MANIFEST_BYTES = 256 * 1024 * 1024;
/** The most JSON files of the folder itself looked at for a manifest. */
const MOST_CANDIDATES = 32;

let busy = false;

/** The folder of the file at `path`, without the slash at its end. */
const folderOf = (path) => path.slice(0, path.lastIndexOf("/"));

/** File > Open Library Folder: a folder the user chooses, opened on a unit of the library its manifest describes. */
export async function openLibraryFolder() {
  if (!shell.pickLibrary || busy || modal() || isLoading()) return;
  busy = true;
  try {
    const picked = await shell.pickLibrary();
    if (!picked) return;
    // the manifest is one of the JSON files of the folder itself, not of a folder in it
    const candidates = picked.manifests
      .filter((f) => folderOf(f.path) === picked.root && f.size <= MANIFEST_BYTES)
      .sort((a, b) => a.path.localeCompare(b.path));
    if (candidates.length > MOST_CANDIDATES) {
      throw new Error(m`The folder has ${candidates.length} JSON files, more than the ${MOST_CANDIDATES} looked at for a library's manifest.`);
    }
    const found = [];
    for (const file of candidates) {
      let json;
      try { json = JSON.parse(await file.read()); }
      catch { continue; }
      if (json && typeof json === "object" && json.format === 2 && json.units) found.push({ file, json });
    }
    if (!found.length) throw new Error(m("The folder has no library manifest: a JSON file of format 2 with units, in the folder itself."));
    const one = found.length === 1 ? found[0] : await choose({
      title: m("Open Library Folder"),
      text: m`The folder has ${found.length} library manifests. Choose the one to open.`,
      items: found.map((x) => ({ label: x.file.name, value: x })),
    });
    if (!one) return;
    // (a shell that makes a library's folders readable only once it is opened, the local program's, opens it now)
    const opened = one.file.open ? await one.file.open() : null;
    await openLibrary(one.json, folderOf(one.file.path), opened?.sourceFor ?? picked.sourceFor, one.file.name);
  } catch (error) {
    await inform({ title: m("Open Library Folder"), paragraphs: [m`Could not open the library: ${error.message || error}`] });
  } finally {
    busy = false;
  }
}

/**
 * Open the library whose manifest is the file `source` that the user opened (File > Open, the command line, Open With),
 * as its shell found it to be one by its content (`shell.libraryManifest`): `text`, and `sourceFor`, the shell's
 * source of a file of the library. What is wrong with the manifest is told, and so is `error`, why the shell refused it.
 */
export async function openManifestFile({ text, sourceFor, error: refused }, source) {
  const path = source.path.replaceAll("\\", "/");
  try {
    if (refused) throw refused;
    return await openLibrary(JSON.parse(text), folderOf(path), sourceFor, path.slice(path.lastIndexOf("/") + 1));
  } catch (error) {
    await inform({ title: m("Open"), paragraphs: [m`Could not open the library: ${error.message || error}`] });
    return false;
  }
}

/**
 * Open the library that the manifest `json` describes, in the folder `root`, on the unit the user picks among those it
 * offers; `sourceFor(path)` gives the shell's source of a file of it. Throws what is wrong with the manifest.
 */
export async function openLibrary(json, root, sourceFor, name) {
  const library = libraryOf(json, root, sourceFor, name);
  const id = await chooseEntryUnit(library);
  if (id === null) return false;
  const opened = await openSource(unitSource(library, id), false);
  if (opened && library.level) showLevel(library.level);
  return opened;
}

/** The unit to open first: the only entry, or the one the user picks among them; null when they pick none. */
async function chooseEntryUnit(library) {
  if (library.entries.length === 1) return library.entries[0];
  const picked = await choose({
    title: m("Open a Unit"),
    text: m`${library.title?.en ?? library.title ?? library.name} offers ${library.entries.length} units to open.`,
    items: library.entries.map((id) => ({ label: library.label(id), value: id })),
    filter: library.entries.length > 8,
  });
  return picked ?? null;
}
