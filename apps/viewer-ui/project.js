import { m, tr } from "./i18n.js";
// Projects: the files of the Library in one ZIP archive with their manifest, rnl-project.json
// (manifest.js), which says the entry, the pool in its order, the formats chosen, the level shown,
// the desktop's PATH and the Library's settings. Download Project (web) and Save Project (desktop)
// write one; Open Project reads one back: its files go in the Library, and its entry opens as it was.
import { form, inform, modal } from "./dialog.js";
import { changes, fileText, hasBuffer } from "./edits.js";
import { confirmLeave, note } from "./editor.js";
import { showLevel, showManifestLevel } from "./manifest-bar.js";
import { currentDisplay, displayBox, offerDisplay } from "./display.js";
import { prepareProjectFiles } from "./library-files.js";
import { checkManifest, loadManifest, PROJECT_MANIFEST, writeManifest } from "./manifest.js";
import { currentSource, isLoading, openSource } from "./open.js";
import { setPane, setSidebar } from "./panels.js";
import { isLibraryChanging, pathGroups, projectSnapshot, setProjectFiles } from "./pool.js";
import { reviewProject } from "./project-review.js";
import { shell } from "./shell.js";
import { sourcePath } from "./source-path.js";
import { current, doc } from "./state.js";
import { load } from "./util.js";
import { entrySource } from "./visit-source.js";
import { archiveNames, libraryZip, projectPaths, readZip } from "./zip.js";

const encoder = new TextEncoder();
let busy = false;

const canonical = (path) => path.replace(/^\/?<pool>(?=\/)/, "");
const baseName = (path) => path.replace(/\/+$/, "").split("/").pop();
const stem = (path) => baseName(path).replace(/\.[^.]*$/, "") || "project";

async function bytesOf(value) {
  if (value == null) throw new Error("The file could not be read.");
  if (typeof value === "string") return encoder.encode(value);
  if (value instanceof Blob) return new Uint8Array(await value.arrayBuffer());
  return value instanceof Uint8Array ? value : new Uint8Array(value);
}

/**
 * The reader of a Library file whose text, an edit's, is written in the encoding of the file on the desktop's disk
 * (`shell.encodeLike`: Latin-1, UTF-8 with or without its byte order mark, as Save keeps it); a file's own bytes are
 * kept as they are. Text that has no file on disk, or that its encoding cannot hold, is written in UTF-8.
 */
function inOwnEncoding(file) {
  return async () => {
    const value = await file.read();
    if (typeof value !== "string" || file.path.startsWith("<")) return value;
    try { return await shell.encodeLike(file.path, value); } catch { return value; }
  };
}

/** The level shown, as a manifest names it: a subcircuit's name, or "(top)". */
function levelName() {
  const level = doc?.levels[current];
  return level?.kind === "subckt" ? level.title : "(top)";
}

/**
 * The file shown, as the Library names it, when it is not the entry: a file read alone in the context of its entry
 * (per-file loading), which a project opens in that context again; null otherwise.
 */
function shownPath() {
  const shown = doc?.file ? doc.files.find((f) => f.path === doc.file) : null;
  return shown && shown !== doc.files[0] ? canonical(sourcePath(doc, shown)) : null;
}

/** The path of the file the document shown was read from, as the Library names it. */
function entryPath(source) {
  if (doc?.files[0]) {
    if (source?.temporary) return `<temporary>/${source.name || "clipboard.sp"}`;
    return canonical(sourcePath(doc, doc.files[0]));
  }
  return canonical(source.path || `/${source.name}`);
}

/**
 * The names the Library's files have in the archive, relative: the web's are rooted in its workspace
 * already; the desktop's lose the directory all of them are in, so that includes between them, `..`
 * among them, resolve where the project is opened. A file on another drive keeps its drive's name.
 */
function relativeNames(paths) {
  if (shell.platform !== "desktop") return paths;
  const same = (a, b) => (shell.formatKey ? shell.formatKey(a) === shell.formatKey(b) : a === b);
  let common = null;
  for (const path of paths) {
    if (path.startsWith("<")) continue;
    const dir = path.split("/").slice(0, -1);
    if (common === null) { common = dir; continue; }
    let k = 0;
    while (k < common.length && k < dir.length && same(common[k], dir[k])) k++;
    common = common.slice(0, k);
  }
  const depth = common?.length ?? 0;
  return paths.map((path) => (path.startsWith("<") ? path : path.split("/").slice(depth).join("/")));
}

/**
 * What a project holds: its files, by name in the archive, with how to read each, and its manifest's
 * fields. The Library's files, the document's own and those of an external manifest shown come first,
 * then the desktop's PATH directories, each under PATH/<n>-<name>/.
 */
export function projectContents() {
  const source = currentSource();
  if (!source) throw new Error(m("Open a netlist first."));
  const snapshot = projectSnapshot();
  const rawItems = snapshot.items.filter((item) => !item.builtin);
  const sourceOwner = shell.commentOwner?.(entrySource(source)) ?? null;
  const edited = (path) => (hasBuffer(path) ? fileText(path) : null);
  const prepared = prepareProjectFiles({ items: rawItems, temporary: snapshot.temporary, sourceOwner }, source, doc, edited, changes(false), shell.readFile);
  const items = prepared.items;
  const files = prepared.files
    .filter((file) => !file.path.startsWith("<bundled>"))
    .map((file) => (shell.encodeLike ? { ...file, read: inOwnEncoding(file) } : file));
  const external = source.external;
  if (external) {
    for (const [path, text] of Object.entries(external.files)) {
      if (!files.some((file) => file.path === path)) files.push({ path, read: () => text, required: false });
    }
  }
  const entry = entryPath(source);
  const shown = shownPath();
  const names = relativeNames(files.map((file) => file.path));
  const byPath = new Map(files.map((file, k) => [file.path, k]));
  const pool = [...(external ? source.pool : []), ...items.map((item) => canonical(item.path))]
    .filter((path, k, all) => byPath.has(path) && all.indexOf(path) === k);
  const groups = pathGroups();
  const paths = [];
  const pathKey = (path) => (shell.formatKey ? shell.formatKey(path) : path);
  const docFileKeys = new Set((doc?.files ?? []).map((f) => pathKey(canonical(sourcePath(doc, f)))));
  // a file's address, when it has one, says where it was from
  const entries = files.map((file, k) => ({
    name: names[k],
    path: file.path,
    read: file.read,
    url: addressOf(file.path, items, source) ?? undefined,
    required: Boolean(file.required || file.path === entry || (shown !== null && file.path === shown)),
    ...(file.requires?.length ? { _requires: file.requires } : {}),
  }));
  const searched = pool.map((path) => byPath.get(path));
  groups.forEach((group, n) => {
    const dir = `PATH/${n + 1}-${baseName(group.dir) || "path"}`;
    const prefix = group.dir.replace(/\\/g, "/").replace(/\/?$/, "/");
    paths.push({ dir, subfolders: group.subfolders });
    for (const path of group.files) {
      const rest = path.startsWith(prefix) ? path.slice(prefix.length) : baseName(path);
      searched.push(entries.length);
      entries.push({ name: `${dir}/${rest}`, path, read: () => shell.readFile(path), required: docFileKeys.has(pathKey(canonical(path))) });
    }
  });
  // each file has its name in the archive, portable, and its path in the project, which the manifest lists and the
  // netlists include: its own where it can (`gain%20.inc`), though the archive's escapes it (`gain%2520.inc`)
  const members = archiveNames([PROJECT_MANIFEST, ...entries.map((e) => e.name)]).slice(1);
  const final = projectPaths(entries.map((e) => e.name), members);
  entries.forEach((e, k) => { e.name = final[k]; e.member = members[k]; });
  // Map canonical dependency paths onto final project names (`requires?: string[]`) for pre-download review.
  const entryIndex = byPath.get(entry);
  if (entryIndex === undefined && entries[0]) entries[0].required = true;
  for (const e of entries) {
    if (!e._requires) continue;
    const deps = [];
    for (const p of e._requires) {
      if (p.startsWith("<bundled>")) continue;
      const k = byPath.get(p);
      if (k === undefined) throw new Error(`Missing project dependency ${p} for ${e.name}.`);
      const name = entries[k].name;
      if (name !== e.name && !deps.includes(name)) deps.push(name);
    }
    delete e._requires;
    if (deps.length) e.requires = deps;
  }
  const formats = {};
  for (const [index, e] of entries.entries()) {
    const name = snapshot.chosenFormat(e.path, e.url, files[index]?.source ?? source);
    if (name) formats[e.name] = name;
  }
  return {
    entries,
    entry: entries[entryIndex]?.name ?? entries[0]?.name,
    pool: searched.map((k) => entries[k].name),
    formats,
    level: levelName(),
    file: shown === null ? null : entries[byPath.get(shown)]?.name ?? null,
    paths: paths.map(({ dir, subfolders }) => ({ path: dir, subfolders })),
    settings: { autoInclude: load("auto-include", true) === true },
    name: stem(entry),
  };
}

/** The archive of the project shown: rnl-project.json first, then its files. */
async function projectZip(contents) {
  const files = [];
  let size = 0;
  const limit = shell.projectLimits?.projectBytes;
  for (const e of contents.entries) {
    try {
      const bytes = await bytesOf(await e.read());
      size += bytes.length;
      if (limit && size > limit) throw new Error(m("The project is too large to save in this viewer."));
      files.push({ path: e.name, member: e.member, bytes, url: e.url });
    }
    catch (error) { throw new Error(`${e.path}: ${error.message || error}`); }
  }
  const manifest = await writeManifest({ archive: true, entry: contents.entry, files, pool: contents.pool, formats: contents.formats,
    level: contents.level, file: contents.file, paths: contents.paths, settings: contents.settings, display: contents.display });
  const json = `${JSON.stringify(manifest, null, 2)}\n`;
  // (the names are those of the manifest, made once by archiveNames: the archive writes them as they are)
  return libraryZip([{ path: PROJECT_MANIFEST, read: () => json }, ...files.map((f) => ({ path: f.member, read: () => f.bytes }))], { named: true });
}

/**
 * Ask, before a manifest of links is written, whether to write the display settings
 * shown into it: those settings, {} for none, or null when the user cancels.
 */
async function askDisplay(title, action) {
  const { row, box } = displayBox();
  const keep = await form({ title, text: "", parts: [row], action, answer: () => box.checked });
  if (keep === null) return null;
  return keep ? currentDisplay() : {};
}

/** File > Download Project (web) or Save Project (desktop). */
export async function saveProject() {
  if (!shell.saveProject || busy || modal() || isLibraryChanging()) return;
  const title = shell.platform === "web" ? m("Download Project") : m("Save Project");
  busy = true;
  let preparing = false;
  try {
    const contents = await reviewProject(projectContents(), {
      title, action: shell.platform === "web" ? tr("Download") : tr("Save"), ...displayBox(),
    });
    if (!contents) return;
    contents.display = contents.writeDisplay ? currentDisplay() : {};
    const saved = await shell.saveProject(`${contents.name}.zip`, async () => {
      preparing = true;
      note(m("Preparing project ZIP…"), 0);
      return projectZip(contents);
    });
    if (saved) note(shell.platform === "web" ? m`Downloaded project (${contents.entries.length} files).` : m`Saved project ${saved}.`);
  } catch (error) {
    if (preparing) note("");
    await inform({ title, paragraphs: [m`Could not save the project: ${error.message || error}`] });
  } finally {
    busy = false;
  }
}

/**
 * File > Open Project: read a project's archive, put its files where the shell keeps them (the web's
 * page, a folder the desktop asks for), make them the Library's files, with the formats and settings
 * it gives, and open its entry at its level.
 */
export async function openProject() {
  if (!shell.pickProject || busy || modal() || isLibraryChanging() || isLoading()) return;
  busy = true;
  try {
    const picked = await shell.pickProject();
    if (!picked) return;
    const archive = readZip(picked.bytes);
    const listed = archive.get(PROJECT_MANIFEST);
    if (!listed) throw new Error(m`${picked.name} is not a project: it has no ${PROJECT_MANIFEST}.`);
    const limits = shell.projectLimits;
    if (limits?.projectBytes && listed.size > limits.projectBytes) throw new Error(m`${PROJECT_MANIFEST} is too large.`);
    let json;
    try { json = JSON.parse(new TextDecoder().decode(await listed.read())); }
    catch { throw new Error(m`${PROJECT_MANIFEST} is not JSON.`); }
    const size = Array.isArray(json.files) ? json.files.reduce((sum, file) => sum + (Number(file?.size) || 0), 0) : 0;
    if (limits?.projectBytes && size > limits.projectBytes) {
      const mb = (bytes) => Math.ceil(bytes / (1024 * 1024));
      throw new Error(m`The project holds ${mb(size)} MB, more than this page opens (${mb(limits.projectBytes)} MB). Open it in the desktop viewer.`);
    }
    const manifest = checkManifest(json, { archive: true, limits });
    for (const file of manifest.files) {
      const member = file.member ?? file.path;
      if (archive.get(member)?.size !== file.size) throw new Error(m`${member} is missing or has a different size in the archive.`);
    }
    if (!(await confirmLeave(m("open a project")))) return;
    const root = await shell.projectRoot(picked, json, archive);
    if (!root) return;
    const read = await loadManifest(json, { root, limits, readFile: async (path) => (archive.has(path) ? archive.get(path).read() : null) });
    const { source, items } = await shell.projectSource(read, picked);
    if (!(await setProjectFiles(items, read.formats, read.settings, source))) return;
    setSidebar(true);
    setPane("files");
    if (await openSource(source, false, undefined, false, null, null, true)) {
      // a level of a file the entry includes opens in the context of the entry, as it was shown
      await showLevel(read.level, read.file);
      const files = new Set(Object.keys(read.files).map((path) => path.replace(/\\/g, "/")));
      await offerDisplay(read.display, picked.name, read.displayIgnored, (path) => files.has(path.replace(/\\/g, "/")));
    }
  } catch (error) {
    await inform({ title: m("Open Project"), paragraphs: [m`Could not open the project: ${error.message || error}`] });
  } finally {
    busy = false;
  }
}

/**
 * The address of the Library's file at `path`, or null when it has none: a public package's, a file's
 * of a URL and those it includes (the source's `address`), or an external manifest's.
 */
function addressOf(path, items, source) {
  for (const item of items) {
    if (canonical(item.path) !== path) continue;
    if (item.url) return item.url;
    const address = item.source?.address?.(path);
    if (address) return address;
  }
  if (source?.external) return source.external.urls?.[path] ?? null;
  return source?.address?.(path) ?? null;
}

/**
 * File > Download Manifest (web): the manifest of the Library's files by their addresses alone, with
 * how they are set up, which Load Manifest or `?manifest=` opens as it is shown. Each file is fetched
 * again, for its SHA-256 and to see that it is still what the page holds. A file without an address,
 * or with changes, cannot be in it: Download Project keeps those.
 */
export async function downloadManifest() {
  if (!shell.saveManifest || busy || modal() || isLibraryChanging()) return;
  busy = true;
  const title = m("Download Manifest");
  try {
    const contents = projectContents();
    if (Object.keys(changes(false)).length) throw new Error(m("A manifest only links to URLs and cannot include unsaved edits. Use Download Project to save a ZIP archive with your changes."));
    const local = contents.entries.filter((e) => !e.url);
    if (local.length) {
      throw new Error(m`Local files have no web URL (${local.slice(0, 3).map((e) => e.name).join(", ")}${local.length > 3 ? "…" : ""}). Use Download Project to save them in a ZIP archive.`);
    }
    const display = await askDisplay(title, "Download");
    if (display === null) return;
    note(m("Fetching the library's files again…"), 0);
    const files = [];
    for (const e of contents.entries) {
      const url = e.url;
      const response = await fetch(url, { cache: "no-store" });
      if (!response.ok) throw new Error(m`${url} could not be fetched: ${response.status}.`);
      const bytes = new Uint8Array(await response.arrayBuffer());
      const held = await bytesOf(await e.read());
      if (!sameText(bytes, held)) {
        throw new Error(m`${e.name} is not what ${url} holds now. Download Project keeps the file as it is shown.`);
      }
      files.push({ path: e.name, bytes, url });
    }
    const manifest = await writeManifest({ entry: contents.entry, files, pool: contents.pool, formats: contents.formats, level: contents.level,
      file: contents.file, settings: contents.settings, display, id: contents.name });
    await shell.saveManifest(`${contents.name}.json`, `${JSON.stringify(manifest, null, 2)}\n`);
    note(m`Downloaded the manifest of ${files.length} files.`);
  } catch (error) {
    note("");
    await inform({ title, paragraphs: [m`Could not download the manifest: ${error.message || error}`] });
  } finally {
    busy = false;
  }
}

/** Whether two files hold the same text, as the core reads them, whatever their bytes. */
function sameText(a, b) {
  const text = (bytes) => {
    try { return new TextDecoder("utf-8", { fatal: true }).decode(bytes).replace(/^\uFEFF/, ""); }
    catch { return [...bytes].map((b) => String.fromCharCode(b)).join(""); }
  };
  return text(a) === text(b);
}

/** File > Load Manifest (web): a manifest file the user chooses, opened as `?manifest=` opens one. */
export async function openManifest() {
  if (!shell.pickManifest || busy || modal() || isLibraryChanging() || isLoading()) return;
  busy = true;
  try {
    const picked = await shell.pickManifest();
    if (!picked) return;
    let json;
    try { json = JSON.parse(picked.text); }
    catch { throw new Error(m`${picked.name} is not JSON.`); }
    checkManifest(json);
    const source = shell.sourceFromManifestJson(json, picked.name);
    if (await openSource(source, false)) {
      await showManifestLevel(source);
      const external = source.external;
      await offerDisplay(external?.display, picked.name, external?.displayIgnored,
        (path) => !!external && (path in external.files || external.pool.includes(path)));
    }
  } catch (error) {
    await inform({ title: m("Load Manifest"), paragraphs: [m`Could not load the manifest: ${error.message || error}`] });
  } finally {
    busy = false;
  }
}
