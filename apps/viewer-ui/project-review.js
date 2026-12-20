// Review one export snapshot. Keep the archive names and readers chosen before the
// dialog opened, including any suffixes assigned to avoid portable name collisions.
import { form } from "./dialog.js";
import { m, setAttr, setText } from "./i18n.js";
import { PROJECT_MANIFEST } from "./manifest.js";

// Source indices and pool prefixes belong to one reading only. Compare each
// include and subcircuit call by its destination in the portable project.
// This also catches a redirect when both destinations are still in the graph.
export function projectReading(outline, nameOf) {
  const names = outline.files.map(nameOf);
  const files = new Map();
  for (const [i, file] of outline.files.entries()) {
    const links = new Map(), calls = new Map(), definitions = [];
    for (const { line, file: target } of file.includes) links.set(`include:${line}`, names[target]);
    for (const [position, index] of file.levels.entries()) {
      const level = outline.levels[index];
      if (level.kind === "subckt") definitions.push(level);
      for (const call of level.calls) {
        const key = `call:${position}:${call.master}`;
        const target = call.level == null ? null : outline.levels[call.level];
        calls.set(key, { master: call.master, target });
        if (target) links.set(key, names[target.file]);
      }
    }
    files.set(names[i], { hash: file.text_hash, format: file.format, links, calls, definitions });
  }
  return files;
}

function changed(path) {
  throw new Error(`${path}: ${m("The project dependencies could not be verified. Check the draft and try again. Your edits are still kept.")}`);
}

function redirected(actual, expected) {
  throw new Error(m`Reopening this project would use ${actual} instead of ${expected}. Check the selected files and try again.`);
}

const fold = name => name.replace(/[A-Z]/g, c => c.toLowerCase());
function named(items, name, format) {
  const exact = items.filter(item => item.name === name);
  const matches = exact.length || format !== "spice" ? exact : items.filter(item => fold(item.name) === fold(name));
  return matches.length === 1 ? matches[0] : null;
}

function matches(name, definition, format) {
  return name === definition || (format === "spice" && fold(name) === fold(definition));
}

// A retry only consults the captured unit graph and archive names, never the
// live library or an entry resolved from the user's reduced selection.
export function bindingSnapshot({ library, id }, names, readings) {
  const bindings = new Map();
  for (const key of [id, ...readings.keys()]) {
    bindings.set(key, library.units.get(key).uses.map(use => ({
      ...use, path: names.get(library.entryPath(use.unit)),
    })));
  }
  return { id, bindings, readings };
}

// Traverse calls, not the entire manifest. An entry path may describe several
// units with different uses, so queue and deduplicate by id within this library.
export async function collectUnitReadings(unit, outline, visited, read) {
  const pending = new Map([[unit.id, outline]]);
  const records = [];
  for (const [id, graph] of pending) {
    const uses = unit.library.units.get(id).uses;
    for (const level of graph.levels) {
      for (const call of level.calls) {
        const use = named(uses, call.master, graph.files[level.file]?.format);
        if (!use || pending.has(use.unit) || !visited.has(unit.library.entryPath(use.unit))) continue;
        const record = await read(use.unit);
        pending.set(use.unit, record.document.outline);
        records.push(record);
      }
    }
  }
  return records;
}

// An unresolved call may have been ambiguous only after the optional pool
// files joined it. Ask the same reader, without parsing diagnostic prose.
// Find a transition from resolved to unresolved in the original pool order.
async function checkMissing(pool, path, key, master, expected, definition) {
  if (!pool || !pool.names.has(expected) || !pool.extras.length) return;
  const resolves = async count => {
    const reading = await pool.read(count);
    const file = reading.get(path);
    const target = file?.calls.get(key)?.target;
    return file?.links.get(key) === expected && target?.kind === "subckt" &&
      matches(target.title, definition, reading.get(expected)?.format);
  };
  if (!await resolves(0)) return;
  let lo = 0, hi = pool.extras.length;
  while (hi - lo > 1) {
    const mid = Math.floor((lo + hi) / 2);
    if (await resolves(mid)) lo = mid;
    else hi = mid;
  }
  const conflict = pool.extras[lo];
  throw new Error(m`Reopening this project cannot resolve ${master} from ${expected}. Check ${conflict} and try again.`);
}

// A format-2 unit reads its bindings as interfaces, not local levels. A
// format-1 project can instead find a visited unit through Auto Include.
// Expand only those calls, from the library readings captured before review.
// Keep the original graph intact for a retry with a different selection.
export async function expandBindings(before, after, unit, pool = null) {
  const expanded = new Map();
  const pending = new Map([[unit.id, before]]);
  for (const [id, reading] of pending) {
    const uses = unit.bindings.get(id);
    for (const [path, file] of reading) {
      const links = new Map(file.links);
      const reopened = after.get(path);
      for (const [key, { master }] of file.calls) {
        const actual = reopened?.links.get(key);
        const use = named(uses, master, file.format);
        if (!use) continue;
        const expected = use.path;
        const original = unit.readings.get(use.unit);
        const entry = original?.get(expected);
        if (!actual) {
          if (entry && reopened?.calls.has(key) && matches(use.name, use.definition, entry.format)) {
            await checkMissing(pool, path, key, master, expected, use.definition);
            if (pool?.names.has(expected)) changed(expected);
          }
          continue;
        }
        if (!expected) changed(actual);
        if (actual !== expected) redirected(actual, expected);
        if (!entry) changed(expected);
        if (!pending.has(use.unit)) pending.set(use.unit, original);
        const target = reopened.calls.get(key).target;
        const definition = named(entry.definitions.map(level => ({ name: level.title, level })),
          use.definition, entry.format)?.level;
        if (!definition || target.kind !== "subckt" || definition.title !== target.title ||
            definition.lines?.[0] !== target.lines?.[0]) changed(expected);
        links.set(key, expected);
      }
      const prior = expanded.get(path);
      if (prior && (prior.hash !== file.hash || prior.format !== file.format ||
          prior.links.size !== links.size || [...links].some(([key, name]) => prior.links.get(key) !== name))) changed(path);
      expanded.set(path, { ...file, links });
    }
  }
  return expanded;
}

export function verifyReading(before, after) {
  // A second copy can be harmless. Its decoded text, dialect and every
  // downstream resolution must agree, not just its basename or its bytes.
  const replaced = new Set(), replacements = new Set();
  function equivalent(expected, actual) {
    const a = before.get(expected), b = after.get(actual);
    if (!a || !b || a.hash !== b.hash || a.format !== b.format || a.links.size !== b.links.size) return false;
    for (const [key, name] of a.links) if (b.links.get(key) !== name) return false;
    return true;
  }
  // Compare edges first so a shadowing extra can be identified by both paths.
  // Diagnostics already present in the original are not a reason to refuse it.
  for (const [path, file] of before) {
    const other = after.get(path);
    if (!other) continue;
    for (const [key, expected] of file.links) {
      const actual = other.links.get(key);
      if (actual && actual !== expected) {
        if (equivalent(expected, actual)) {
          replaced.add(expected);
          replacements.add(actual);
          continue;
        }
        redirected(actual, expected);
      }
    }
  }
  for (const [path, file] of before) {
    const other = after.get(path);
    if (!other && replaced.has(path)) continue;
    if (!other || file.hash !== other.hash || file.format !== other.format) changed(path);
    for (const [key, name] of file.links) if (!other.links.has(key)) changed(name);
    for (const [key, name] of other.links) if (!file.links.has(key)) changed(name);
  }
  for (const path of after.keys()) if (!before.has(path) && !replacements.has(path)) changed(path);
}

/** Snapshot level definitions, calls, and include/section links per file so `.lib` section drift is detected even within one file. */
function levelSignatures(outline, nameOf) {
  const names = (outline.files || []).map((f, i) => nameOf(f, i));
  const byFile = new Map();
  for (const [i, file] of (outline.files || []).entries()) {
    const name = names[i];
    const sigs = (file.levels || []).map((idx) => {
      const lv = outline.levels[idx];
      if (!lv) return null;
      const parentLv = lv.parent == null ? null : outline.levels[lv.parent];
      const parentSig = parentLv ? [parentLv.kind, parentLv.title] : null;
      const calls = (lv.calls || []).map((c) => [
        c.master,
        c.count ?? 0,
        c.instances ?? [],
        c.lines ?? [],
      ]);
      return JSON.stringify([lv.kind, lv.title, lv.lines ?? null, parentSig, lv.instances ?? 0, lv.ports ?? [], calls]);
    });
    const includes = (file.includes || []).map((inc) => JSON.stringify([
      inc.line,
      names[inc.file] ?? null,
      inc.section ?? null,
    ]));
    byFile.set(name, { levels: sigs, includes });
  }
  return byFile;
}

/** Normalize a compiled BuildContext binding list onto portable archive logical paths for exact identity comparison. */
function normalizedBindings(bindings, mapPath) {
  return (bindings || []).map((b) => ({
    from: b.from ? mapPath(b.from) : "",
    name: b.name,
    entry: mapPath(b.entry),
    definition: b.definition,
    symbol: b.symbol ? mapPath(b.symbol) : null,
    candidates: (b.candidates || []).map((c) => ({
      entry: mapPath(c.entry),
      definition: c.definition,
      symbol: c.symbol ? mapPath(c.symbol) : null,
      label: c.label ?? null,
    })),
  })).sort((a, b) => JSON.stringify(a).localeCompare(JSON.stringify(b)));
}

/** Normalize a BuildContext `include_redirects` map (including `.lib` section targets) onto portable logical paths. */
function normalizedIncludeRedirects(redirects, mapPath) {
  const out = [];
  for (const [scopeKey, rules] of Object.entries(redirects || {})) {
    const mappedScope = scopeKey ? mapPath(scopeKey) : "";
    for (const [matchKey, rule] of Object.entries(rules || {})) {
      if (!rule || typeof rule !== "object") continue;
      if (rule.kind === "sections" && rule.sections) {
        const secs = Object.entries(rule.sections)
          .map(([sec, target]) => [sec, target?.to ? mapPath(target.to) : "", target?.section ?? null])
          .sort((a, b) => a[0].localeCompare(b[0]));
        out.push([mappedScope, matchKey, "sections", secs]);
      } else if (rule.to) {
        out.push([mappedScope, matchKey, "direct", mapPath(rule.to), rule.section ?? null]);
      }
    }
  }
  return out.sort((a, b) => JSON.stringify(a).localeCompare(JSON.stringify(b)));
}

/** Normalize a BuildContext `package_redirects` map onto portable logical paths. */
function normalizedPackageRedirects(redirects, mapPath) {
  const out = [];
  for (const [scopeKey, rules] of Object.entries(redirects || {})) {
    const mappedScope = scopeKey ? mapPath(scopeKey) : "";
    for (const [pkgKey, rule] of Object.entries(rules || {})) {
      if (!rule || typeof rule !== "object") continue;
      if (rule.kind === "versions" && rule.versions) {
        const vers = Object.entries(rule.versions)
          .map(([ver, to]) => [ver, to ? mapPath(to) : ""])
          .sort((a, b) => a[0].localeCompare(b[0]));
        out.push([mappedScope, pkgKey, "versions", vers]);
      } else if (rule.to) {
        out.push([mappedScope, pkgKey, "direct", mapPath(rule.to)]);
      }
    }
  }
  return out.sort((a, b) => JSON.stringify(a).localeCompare(JSON.stringify(b)));
}

function normalizeWsPath(raw) {
  if (typeof raw !== "string" || !raw) return "";
  const slash = raw.replaceAll("\\", "/");
  const lead = slash.startsWith("/") ? "/" : "";
  const parts = [];
  for (const seg of slash.slice(lead.length).split("/")) {
    if (!seg || seg === ".") continue;
    if (seg === ".." && parts.length && parts.at(-1) !== "..") parts.pop();
    else parts.push(seg);
  }
  return lead + parts.join("/");
}

function wsDirname(path) {
  const norm = normalizeWsPath(path);
  const slash = norm.lastIndexOf("/");
  if (slash < 0) return "";
  if (slash === 0) return "/";
  return norm.slice(0, slash);
}

function joinWsNormalized(baseDir, rel) {
  const cleanRel = String(rel || "").replaceAll("\\", "/");
  if (cleanRel.startsWith("/")) return normalizeWsPath(cleanRel);
  const base = normalizeWsPath(baseDir);
  if (!base) return normalizeWsPath(cleanRel);
  if (base === "/") return normalizeWsPath(`/${cleanRel}`);
  return normalizeWsPath(`${base}/${cleanRel}`);
}

/**
 * Return any paths in `outline.missing` that are NOT explained by a benign `RNL9004`
 * (`host-include-via-search-path`) probe miss preceding a successful pool/PATH fallback.
 */
export function unexplainedOutlineMissing(outline, buildContext = null) {
  const missing = outline?.missing;
  if (!Array.isArray(missing) || missing.length === 0) return [];
  const allowedProbes = new Set();
  const baseDirs = buildContext?.base_dirs || {};
  const filePaths = buildContext?.file_paths || {};
  const scopePaths = buildContext?.scope_paths || [];
  const searchPaths = buildContext?.search_paths || [];
  const addSearchDir = (entry, target) => {
    const dir = typeof entry === "string" ? entry : entry?.path;
    if (typeof dir === "string" && dir) {
      allowedProbes.add(joinWsNormalized(dir, target));
    }
  };
  for (const d of outline.diagnostics || []) {
    if (!d || d.severity === "error") continue;
    if (d.name !== "host-include-via-search-path" && d.code !== "RNL9004") continue;
    const match = /^include (.+?) resolved through the file pool or PATH to (.+)$/.exec(d.message || "");
    if (!match) continue;
    const target = match[1];
    if (!target || /[\\/:]/.test(target)) continue;
    const rawFrom = d.full_path
      || (typeof d.file_index === "number" ? outline.files?.[d.file_index]?.path : "")
      || d.file
      || "";
    const entryDir = wsDirname(outline.path || "");
    const from = rawFrom ? joinWsNormalized(entryDir, rawFrom) : normalizeWsPath(outline.path || "");
    const baseDir = from && typeof baseDirs[from] === "string" ? baseDirs[from] : wsDirname(from);
    allowedProbes.add(joinWsNormalized(baseDir, target));
    if (from && Array.isArray(filePaths[from])) {
      for (const entry of filePaths[from]) addSearchDir(entry, target);
    }
    if (Array.isArray(scopePaths)) {
      for (const entry of scopePaths) addSearchDir(entry, target);
    }
    if (Array.isArray(searchPaths)) {
      for (const entry of searchPaths) addSearchDir(entry, target);
    }
  }
  return missing.filter((p) => !allowedProbes.has(normalizeWsPath(p)));
}

/**
 * Verify that reopening a Format 3 offline archive in memory preserves every file hash, format,
 * include & subckt link, `.lib` section / level structure, completeness (zero error diagnostics
 * and zero unexplained `outline.missing` paths), redirect rules, and explicit binding/candidate identities.
 */
export function verifyFormat3Reading({
  beforeOutline,
  afterOutline,
  beforeNameOf,
  afterNameOf,
  expectedBindings = [],
  actualBindings = [],
  expectedIncludeRedirects = null,
  actualIncludeRedirects = null,
  expectedPackageRedirects = null,
  actualPackageRedirects = null,
  afterBuildContext = null,
  mapBeforePath = (p) => p,
  mapAfterPath = (p) => p,
}) {
  const before = projectReading(beforeOutline, beforeNameOf);
  const after = projectReading(afterOutline, afterNameOf);
  verifyReading(before, after);

  // Verify section / level structure and include links inside each file (catches `.lib` section drift within one file).
  const beforeLevels = levelSignatures(beforeOutline, beforeNameOf);
  const afterLevels = levelSignatures(afterOutline, afterNameOf);
  for (const [name, sig] of beforeLevels) {
    const reopened = afterLevels.get(name);
    if (
      !reopened
      || reopened.levels.length !== sig.levels.length
      || sig.levels.some((s, k) => reopened.levels[k] !== s)
      || reopened.includes.length !== sig.includes.length
      || sig.includes.some((s, k) => reopened.includes[k] !== s)
    ) {
      changed(name);
    }
  }

  // Full offline completeness: any error-level diagnostic or any unexplained Rust `outline.missing`
  // path (such as a missing direct or transitive `@USE-PACKAGE(path=...)` file) disqualifies export.
  const errDiag = (afterOutline.diagnostics || []).find((d) => d.severity === "error");
  if (errDiag) {
    throw new Error(String(m`Cannot export a complete offline project: ${errDiag.message}`));
  }
  const missing = unexplainedOutlineMissing(afterOutline, afterBuildContext);
  if (missing.length > 0) {
    throw new Error(String(m`Cannot export a complete offline project: missing required file "${mapAfterPath(missing[0])}".`));
  }

  // Verify effective include/section and package redirects match when provided.
  if (expectedIncludeRedirects !== null || actualIncludeRedirects !== null) {
    const expInc = normalizedIncludeRedirects(expectedIncludeRedirects, mapBeforePath);
    const actInc = normalizedIncludeRedirects(actualIncludeRedirects, mapAfterPath);
    if (JSON.stringify(expInc) !== JSON.stringify(actInc)) {
      throw new Error(m("The project dependencies could not be verified. Check the draft and try again. Your edits are still kept."));
    }
  }
  if (expectedPackageRedirects !== null || actualPackageRedirects !== null) {
    const expPkg = normalizedPackageRedirects(expectedPackageRedirects, mapBeforePath);
    const actPkg = normalizedPackageRedirects(actualPackageRedirects, mapAfterPath);
    if (JSON.stringify(expPkg) !== JSON.stringify(actPkg)) {
      throw new Error(m("The project dependencies could not be verified. Check the draft and try again. Your edits are still kept."));
    }
  }

  // Verify explicit binding & multi-version candidate identities match exactly.
  const expB = normalizedBindings(expectedBindings, mapBeforePath);
  const actB = normalizedBindings(actualBindings, mapAfterPath);
  if (JSON.stringify(expB) !== JSON.stringify(actB)) {
    throw new Error(m("The project dependencies could not be verified. Check the draft and try again. Your edits are still kept."));
  }
}

/** A dependency is selected with its consumer. Removing a consumer never removes its
 * dependencies: in particular a sidecar can be excluded without excluding its netlist. */
export function projectSelection(contents) {
  const { entries, entry, file, pool, formats, paths } = contents;
  const byName = new Map(entries.map(e => [e.name, e]));
  const selected = new Set(byName.keys());
  const consumers = new Map();
  function checkLinks() {
    const check = name => {
      if (!selected.has(name)) throw new Error(m`${name} is missing or has a different size in the archive.`);
    };
    check(entry);
    if (file) check(file);
    for (const e of entries) {
      if (e.required) check(e.name);
      if (selected.has(e.name)) for (const name of e.requires ?? []) check(name);
    }
  }
  checkLinks();
  for (const e of entries) {
    for (const name of e.requires ?? []) {
      if (!consumers.has(name)) consumers.set(name, []);
      consumers.get(name).push(e.name);
    }
  }
  // Iterative closure also handles shared dependencies and cycles.
  const required = new Set([entry, ...entries.filter(e => e.required).map(e => e.name)]);
  if (file) required.add(file);
  for (const name of required) {
    for (const dependency of byName.get(name).requires ?? []) required.add(dependency);
  }

  function choose(names, include) {
    const pending = new Set(names);
    for (const name of pending) {
      if (required.has(name) || selected.has(name) === include) continue;
      if (include) selected.add(name);
      else selected.delete(name);
      const linked = include ? byName.get(name).requires : consumers.get(name);
      for (const next of linked ?? []) pending.add(next);
    }
  }

  function snapshot() {
    checkLinks();
    const kept = entries.filter(e => selected.has(e.name));
    const directories = new Set();
    for (const { name } of kept) {
      for (let i = name.indexOf("/"); i >= 0; i = name.indexOf("/", i + 1)) directories.add(name.slice(0, i));
    }
    return {
      ...contents,
      entries: kept,
      pool: pool.filter(name => selected.has(name)),
      formats: Object.fromEntries(Object.entries(formats).filter(([name]) => selected.has(name))),
      paths: paths.filter(dir => directories.has(dir.path)),
    };
  }
  const linked = [...consumers.keys()].some(name => !required.has(name));
  return { selected, required, choose, snapshot, linked };
}

function element(tag, className, text) {
  const el = document.createElement(tag);
  el.className = className;
  if (text !== undefined) setText(el, text);
  return el;
}

export async function reviewProject(contents, { title, action, row, box, extraRows = [], prepare }) {
  const selection = projectSelection(contents);
  const { required, selected } = selection;
  const clipboard = [], extra = [], fixed = [];
  for (const e of contents.entries) {
    // A real folder named temporary/ is ordinary project data.
    if (e.path.startsWith("<temporary>/")) clipboard.push(e);
    else if (required.has(e.name)) fixed.push(e);
    else extra.push(e);
  }
  const header = element("div", "project-summary");
  const count = element("span", "project-count");
  count.setAttribute("role", "status");
  header.append(element("strong", "", m("Files in the ZIP")), count);
  const parts = [header];
  const warning = element("div", "dialog-warning project-warning");
  const paste = element("p", "", m("This project includes clipboard content."));
  const extras = element("p", "", m("Review extra files before sharing. They may include files opened earlier in this tab."));
  warning.append(paste, extras);
  parts.push(warning);
  const list = element("div", "project-files");
  list.tabIndex = 0;
  list.setAttribute("role", "region");
  setAttr(list, "aria-label", m("Files in the ZIP"));
  parts.push(list);
  const boxes = new Map();
  const groups = [];
  function checkbox(names) {
    const input = document.createElement("input");
    input.type = "checkbox";
    input.addEventListener("change", () => {
      selection.choose(names, input.checked);
      refresh();
    });
    return input;
  }
  function group(files, label, kind) {
    if (!files.length) return;
    const section = element("fieldset", "project-group " + kind);
    const legend = element("legend", "");
    const heading = element("label", "dialog-choice");
    const names = files.map(e => e.name).filter(name => !required.has(name));
    if (names.length > 1) {
      const input = checkbox(names);
      groups.push({ input, names });
      heading.append(input);
    }
    heading.append(element("span", "", label), element("span", "project-total", String(files.length)));
    legend.append(heading);
    section.append(legend);
    for (const e of files) {
      const line = element("label", "dialog-choice project-file");
      const input = checkbox([e.name]);
      input.disabled = required.has(e.name);
      boxes.set(e.name, input);
      line.append(input, element("bdi", "project-member", e.member));
      if (input.disabled) line.append(element("span", "project-role", e.name === contents.entry ? m("Entry file") : m("Dependency")));
      section.append(line);
    }
    list.append(section);
  }
  group(clipboard, m("Clipboard content"), "clipboard");
  group(extra, m("Extra files"), "extra");
  group(fixed, m("Required files"), "required");
  const manifest = element("div", "project-manifest");
  manifest.append(element("span", "project-member", PROJECT_MANIFEST), element("span", "project-role", m("Project manifest")));
  list.append(manifest);
  if (selection.linked) parts.push(element("p", "dialog-note",
    m("Selecting a file includes its dependencies. Removing a dependency also removes the files that need it.")));
  parts.push(row);
  for (const extraRow of extraRows) {
    if (extraRow?.row) parts.push(extraRow.row);
  }
  const conflict = element("p", "dialog-warning project-conflict");
  conflict.setAttribute("role", "alert");
  conflict.style.overflowWrap = "anywhere";
  parts.push(conflict);

  function refresh() {
    conflict.hidden = true;
    for (const [name, input] of boxes) input.checked = selected.has(name);
    for (const { input, names } of groups) {
      input.checked = names.every(name => selected.has(name));
      input.indeterminate = !input.checked && names.some(name => selected.has(name));
    }
    paste.hidden = !clipboard.some(e => selected.has(e.name));
    extras.hidden = !extra.some(e => selected.has(e.name));
    warning.hidden = paste.hidden && extras.hidden;
    setText(count, m`${selected.size} of ${boxes.size} selected`);
  }
  refresh();
  // The form stays open on a failed check. Freeze only the choices while checking:
  // Cancel and Escape must still work, and no host picker runs until the form accepts.
  return form({ title, action, parts, wide: true, focus: list, async answer() {
    const extraInputs = extraRows.map((r) => r?.box).filter(Boolean);
    const choices = [box, ...extraInputs, ...groups.map(g => g.input), ...boxes.values()].filter(input => !input.disabled);
    for (const input of choices) input.disabled = true;
    try {
      const extraValues = Object.fromEntries(extraRows.filter((r) => r?.key && r?.box).map((r) => [r.key, r.box.checked]));
      const archive = await prepare(selection.snapshot(), box.checked, extraValues);
      // close() can already have run while the form's close event is still queued.
      return list.closest("dialog")?.open ? archive : undefined;
    } catch (error) {
      setText(conflict, error.message || String(error));
      conflict.hidden = false;
      conflict.scrollIntoView({ block: "nearest" });
      list.focus({ preventScroll: true });
      return undefined;
    } finally {
      for (const input of choices) input.disabled = false;
    }
  } });
}
