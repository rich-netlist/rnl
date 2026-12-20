// Interactive modals for Format 3 library operations:
//   - Dissolve into Session (5-step transactional flow with collision preview & rollback)
//   - View / Edit Manifest JSON (Rust-validated atomic replacement)
//   - Include Redirect picker (session overrides on `.include`/`.lib`/`ahdl_include`)
//   - Multi-version subcircuit version picker (temporary descent, Remember override, port warning)

import { append, m, setAttr, setText, tr } from "./i18n.js";
import { form, inform, modal } from "./dialog.js";
import { displayFollows, offerDisplay } from "./display.js";
import {
  appliedByPhysicalKey,
  dirtyByPhysicalKey,
  dirtyPaths,
  dirtyPhysicalKeys,
  restoreBuffers,
  snapshotBuffers,
  unappliedPaths,
} from "./edits.js";
import { sourcePath } from "./source-path.js";
import {
  collectMountCommentOwners,
  migrateCommentChoices,
  restoreCommentChoices,
  snapshotCommentChoices,
} from "./comment-files.js";
import { currentSource } from "./open.js";
import { current, doc } from "./state.js";
import { entrySource } from "./visit-source.js";
import {
  SESSION_MOUNT_ID,
  executeDissolve,
  extractSubcktPorts,
  logicalPathFromWorkspace,
  mountDisplayName,
  mountStore,
  normalizeIncludeKey,
  normalizeLogicalPath,
  physicalKeyOf,
  planDissolve,
  portsDiffer,
  serializeManifestForJson,
  trustLabel,
  workspacePathOf,
} from "./library-mounts.js";
export { extractSubcktPorts, portsDiffer };
import {
  mergeManifestsViaRust,
  openMountEntry,
  parseManifestViaRust,
  readMountFileText,
  rebuildActiveMount,
  resolveMountPhysicalKey,
} from "./manifest-engine.js";

/** Collect current unsaved physical keys and logical paths from open editor buffers. */
function currentUnsavedSets() {
  const dirty = [...new Set([...dirtyPaths(), ...unappliedPaths()])];
  const unsavedLogicalPaths = new Set();
  const unsavedPhysicalKeys = new Set(dirtyPhysicalKeys());
  const src = entrySource(currentSource());
  const session = mountStore.getSession();
  const activeMount = src?.mountId ? mountStore.getMount(src.mountId) : null;

  for (const p of dirty) {
    const clean = String(p).replaceAll("\\", "/").replace(/^\/?<pool>(?=\/)/, "");
    const lpFromActive = activeMount ? logicalPathFromWorkspace(activeMount, clean) : null;
    const lpFromSession = logicalPathFromWorkspace(session, clean);
    const lp = lpFromSession ?? lpFromActive ?? normalizeLogicalPath(clean.replace(/^\//, ""));
    if (lp) {
      unsavedLogicalPaths.add(lp);
      const entry = session.manifest.files?.[lp] ?? activeMount?.manifest?.files?.[lp];
      if (entry) unsavedPhysicalKeys.add(physicalKeyOf(entry, lp));
    }
  }
  return { unsavedPhysicalKeys, unsavedLogicalPaths };
}

/**
 * Open the transactional Dissolve into Session dialog for an L2 mounted library.
 * Implements all 5 steps of spec §6.2 with conflict preview, unsaved-draft guard,
 * one-time display apply option, and Rust validation before atomic commit.
 */
export async function openDissolveDialog(mountId, { existingSessionPaths = null, onCommitted = null } = {}) {
  if (modal()) return null;
  const mount = mountStore.getMount(mountId);
  if (!mount || mountId === SESSION_MOUNT_ID) return null;

  const { unsavedPhysicalKeys, unsavedLogicalPaths } = currentUnsavedSets();
  const prefixPlan = planDissolve(mountStore, mountId, {
    conflictStrategy: "prefix",
    unsavedPhysicalKeys,
    unsavedLogicalPaths,
    existingSessionPaths,
  });
  const overwritePlan = planDissolve(mountStore, mountId, {
    conflictStrategy: "overwrite",
    unsavedPhysicalKeys,
    unsavedLogicalPaths,
    existingSessionPaths,
  });

  const title = m`Dissolve into Session — ${mountDisplayName(mount)}`;
  const fileCount = Object.keys(mount.manifest.files || {}).length;
  const parts = [];

  const summary = document.createElement("p");
  summary.className = "dissolve-summary";
  const mountName = mountDisplayName(mount);
  const originLabel = m(trustLabel(mount.manifest.trust));
  setText(
    summary,
    fileCount === 1
      ? m`Dissolve "${mountName}" (1 file, ${originLabel}) into Session. Physical sources, trust origins, and netlist text remain unchanged.`
      : m`Dissolve "${mountName}" (${fileCount} files, ${originLabel}) into Session. Physical sources, trust origins, and netlist text remain unchanged.`,
  );
  parts.push(summary);

  let strategy = "prefix";
  const blocker = document.createElement("p");
  blocker.className = "dialog-error dissolve-blocker";
  blocker.setAttribute("role", "alert");
  blocker.hidden = true;
  const overwriteBlockedMessage = () =>
    overwritePlan.reason === "unsaved-drafts" && overwritePlan.unsavedConflicts?.length
      ? m`Cannot overwrite files with unsaved edits: ${overwritePlan.unsavedConflicts.map((c) => c.logicalPath).join(", ")}.`
      : overwritePlan.message;

  const errorBanner = document.createElement("p");
  errorBanner.className = "dialog-error dissolve-error";
  errorBanner.setAttribute("role", "alert");
  errorBanner.hidden = true;

  if (prefixPlan.collisions.length > 0) {
    const warn = document.createElement("p");
    warn.className = "dialog-warning";
    setText(
      warn,
      prefixPlan.collisions.length === 1
        ? m("1 logical path collides with existing Session files.")
        : m`${prefixPlan.collisions.length} logical paths collide with existing Session files.`,
    );
    parts.push(warn);

    const table = document.createElement("table");
    table.className = "dissolve-table";
    const thead = document.createElement("thead");
    const hr = document.createElement("tr");
    for (const label of [m("Library Path"), m("Target in Session"), m("Source")]) {
      const th = document.createElement("th");
      setText(th, label);
      hr.append(th);
    }
    thead.append(hr);
    const tbody = document.createElement("tbody");
    const targetCells = [];
    for (const col of prefixPlan.collisions) {
      const rowEl = document.createElement("tr");
      const c1 = document.createElement("td");
      c1.className = "mono";
      setText(c1, col.logicalPath);
      const c2 = document.createElement("td");
      c2.className = "mono";
      setText(c2, col.prefixedPath);
      targetCells.push({ cell: c2, col });
      const c3 = document.createElement("td");
      setText(c3, m(trustLabel(col.incomingTrust)));
      rowEl.append(c1, c2, c3);
      tbody.append(rowEl);
    }
    table.append(thead, tbody);
    parts.push(table);

    const fieldset = document.createElement("fieldset");
    fieldset.className = "dissolve-strategy";
    const legend = document.createElement("legend");
    setText(legend, m("Collision handling"));
    fieldset.append(legend);

    const makeRadio = (value, text, checked) => {
      const label = document.createElement("label");
      label.className = "dialog-choice";
      const input = document.createElement("input");
      input.type = "radio";
      input.name = "dissolve-strategy";
      input.value = value;
      input.checked = checked;
      append(label, input, text);
      return { label, input };
    };

    const rPrefix = makeRadio("prefix", m`Keep both using prefix "${prefixPlan.prefix}/" (recommended)`, true);
    const rOverwrite = makeRadio("overwrite", m("Overwrite colliding Session files"), false);
    const updateStrategy = () => {
      strategy = rOverwrite.input.checked ? "overwrite" : "prefix";
      for (const { cell, col } of targetCells) {
        setText(cell, strategy === "overwrite" ? m`${col.logicalPath} (overwrite)` : col.prefixedPath);
      }
      if (strategy === "overwrite" && overwritePlan.blocked) {
        setText(blocker, overwriteBlockedMessage());
        blocker.hidden = false;
      } else {
        blocker.hidden = true;
      }
      errorBanner.hidden = true;
    };
    rPrefix.input.addEventListener("change", updateStrategy);
    rOverwrite.input.addEventListener("change", updateStrategy);
    fieldset.append(rPrefix.label, rOverwrite.label);
    parts.push(fieldset);
  } else {
    const cleanNote = document.createElement("p");
    cleanNote.className = "dialog-note";
    setText(cleanNote, m("No logical path collisions detected. All files will merge directly into Session."));
    parts.push(cleanNote);
  }

  let applyDisplayBox = null;
  if (prefixPlan.hasUnappliedDisplay) {
    const row = document.createElement("label");
    row.className = "dialog-choice dissolve-display-opt";
    applyDisplayBox = document.createElement("input");
    applyDisplayBox.type = "checkbox";
    applyDisplayBox.checked = true;
    append(
      row,
      applyDisplayBox,
      m("Apply this library's unapplied display settings once before discarding them"),
    );
    parts.push(row);
  }

  parts.push(blocker, errorBanner);

  const activeSrc = entrySource(currentSource());
  const activeFromMount = activeSrc?.mountId === mountId ? activeSrc.logicalPath : null;
  const activeLevel = doc?.levels?.[current];
  const savedSubcktLevel = activeLevel?.kind === "subckt" ? activeLevel.title : null;

  const committed = await form({
    title,
    parts,
    action: tr("Dissolve into Session"),
    wide: true,
    answer: async () => {
      errorBanner.hidden = true;
      if (strategy === "overwrite" && overwritePlan.blocked) {
        setText(blocker, overwriteBlockedMessage());
        blocker.hidden = false;
        return undefined;
      }
      const storeSnap = mountStore.snapshot();
      const bufferSnap = snapshotBuffers();
      const commentSnap = snapshotCommentChoices();
      const appliedByKey = appliedByPhysicalKey();
      const commentOwners = collectMountCommentOwners(mount);
      const result = await executeDissolve(mountStore, mountId, {
        conflictStrategy: strategy,
        unsavedPhysicalKeys,
        unsavedLogicalPaths,
        existingSessionPaths,
        mergeManifests: mergeManifestsViaRust,
        validateManifest: parseManifestViaRust,
        commentOwners,
        activeFile: activeFromMount,
        applyDisplay: Boolean(applyDisplayBox?.checked),
      });
      if (!result.ok) {
        setText(errorBanner, result.message || m("Could not dissolve library."));
        errorBanner.hidden = false;
        return undefined;
      }
      if (result.remappedActiveFile) {
        try {
          const sessionMount = mountStore.getSession();
          const remappedEdits = {};
          if (appliedByKey.size > 0) {
            for (const [lp, entry] of Object.entries(sessionMount.manifest.files || {})) {
              const pk = physicalKeyOf(entry, `${SESSION_MOUNT_ID}:${lp}`);
              if (appliedByKey.has(pk)) {
                remappedEdits[workspacePathOf(sessionMount, lp)] = appliedByKey.get(pk);
              }
            }
          }
          const ok = await openMountEntry(SESSION_MOUNT_ID, result.remappedActiveFile, {
            keep: true,
            edited: Object.keys(remappedEdits).length ? remappedEdits : undefined,
            navigation: savedSubcktLevel ? { level: savedSubcktLevel } : null,
            confirmed: true,
            promptDisplay: false,
            options: { oneLine: true, keepDirty: true, silentError: true },
          });
          if (!ok) throw new Error(m`Could not reopen ${result.remappedActiveFile} after dissolving.`);
        } catch (error) {
          mountStore.restore(storeSnap);
          restoreBuffers(bufferSnap);
          restoreCommentChoices(commentSnap);
          setText(errorBanner, error instanceof Error ? error.message : String(error));
          errorBanner.hidden = false;
          return undefined;
        }
      }
      migrateCommentChoices(mount, result.remappedCommentOwners, result.pathMap);
      return result;
    },
  });

  if (!committed) return null;

  if (committed.applyDisplayOnce && Object.keys(committed.display || {}).length > 0) {
    const sessionMount = mountStore.getSession();
    const dissolvedWs = new Set(
      [...committed.pathMap.values()].map((lp) => workspacePathOf(sessionMount, lp)),
    );
    await offerDisplay(
      committed.display,
      `dissolved:${mountId}:${Date.now()}`,
      committed.displayIgnored,
      (p) => dissolvedWs.has(p),
    );
  } else if (committed.remappedActiveFile) {
    displayFollows(workspacePathOf(mountStore.getSession(), committed.remappedActiveFile));
  }
  onCommitted?.(committed);
  return committed;
}

/**
 * Open the `View / Edit Manifest JSON…` modal for a mounted L2 library.
 * Validates strictly via Rust (`parseManifestViaRust`) AND verifies rebuild before committing;
 * restores previous snapshot & preserves edits on any error.
 */
export async function openManifestEditorDialog(mountId, { onUpdated = null } = {}) {
  if (modal()) return null;
  const mount = mountStore.getMount(mountId);
  if (!mount || mountId === SESSION_MOUNT_ID) return null;

  const initialJson = `${JSON.stringify(
    serializeManifestForJson(mount.manifest, {
      fileOrder: mountStore.getOrderedFiles(mountId),
      includeOrder: mount.orderMode === "custom",
      manifestBase: mount.base || "",
      rawBaseDirs: mount.rawBaseDirs || null,
    }),
    null,
    2,
  )}\n`;

  const info = document.createElement("p");
  info.className = "dialog-note manifest-editor-meta";
  setText(
    info,
    m`Mount: ${mount.mountId} · Origin: ${m(trustLabel(mount.manifest.trust))} · Validated by the Rust manifest engine before applying.`,
  );

  const editor = document.createElement("textarea");
  editor.className = "manifest-json-input";
  editor.value = initialJson;
  editor.rows = 18;
  editor.spellcheck = false;
  setAttr(editor, "aria-label", m("Manifest JSON"));

  const errorBanner = document.createElement("p");
  errorBanner.className = "dialog-error manifest-json-error";
  errorBanner.setAttribute("role", "alert");
  errorBanner.hidden = true;

  editor.addEventListener("input", () => {
    errorBanner.hidden = true;
  });
  requestAnimationFrame(() => {
    editor.setSelectionRange(0, 0);
    editor.scrollTop = 0;
  });

  const saved = await form({
    title: m`View / Edit Manifest JSON — ${mountDisplayName(mount)}`,
    parts: [info, editor, errorBanner],
    focus: editor,
    action: tr("Validate & Apply"),
    wide: true,
    answer: async () => {
      const text = editor.value;
      const storeSnap = mountStore.snapshot();
      const bufferSnap = snapshotBuffers();
      try {
        const parsed = await parseManifestViaRust({
          input: text,
          origin: mount.origin || "local",
          base: mount.base || "",
        });
        // Refuse committing manifest edits that rebind or remove a file holding unsaved edits.
        const dirtyMap = dirtyByPhysicalKey();
        if (dirtyMap.size > 0) {
          const parsedKeys = new Set(
            Object.entries(parsed.files || {}).map(([lp, e]) => physicalKeyOf(e, `${mountId}:${lp}`)),
          );
          const affected = [];
          for (const [lp, oldEntry] of Object.entries(mount.manifest?.files || {})) {
            const oldPk = physicalKeyOf(oldEntry, `${mountId}:${lp}`);
            if (!dirtyMap.has(oldPk)) continue;
            const nextEntry = parsed.files?.[lp];
            if (nextEntry) {
              const nextPk = physicalKeyOf(nextEntry, `${mountId}:${lp}`);
              if (nextPk !== oldPk) affected.push(lp);
            } else if (!parsedKeys.has(oldPk)) {
              affected.push(lp);
            }
          }
          const activeSrcCheck = entrySource(currentSource());
          if (activeSrcCheck?.mountId === mountId && doc) {
            const candidateMount = { ...mount, manifest: parsed };
            const candidateRootLp = Object.hasOwn(parsed.files || {}, activeSrcCheck.logicalPath)
              ? activeSrcCheck.logicalPath
              : (parsed.entries?.[0] ?? Object.keys(parsed.files || {})[0] ?? activeSrcCheck.logicalPath);
            const candidateWsRoot = workspacePathOf(candidateMount, candidateRootLp);
            const candidateTrust = parsed.files?.[candidateRootLp]?.trust ?? parsed.trust ?? mount.manifest?.trust ?? "local-user";
            for (const [pk, info] of dirtyMap.entries()) {
              const ws = sourcePath(doc, { path: info.path }).replace(/^\/?<pool>(?=\/)/, "");
              const lp = logicalPathFromWorkspace(mount, ws);
              if (!lp || affected.includes(lp)) continue;
              const nextPk = resolveMountPhysicalKey(candidateMount, candidateWsRoot, ws, candidateTrust);
              if (nextPk !== pk) affected.push(lp);
            }
          }
          if (affected.length > 0) {
            throw new Error(
              m`Cannot apply manifest changes: ${affected.join(", ")} has unsaved edits and its physical source changed or was removed. Save or discard edits first.`,
            );
          }
        }
        mountStore.replaceLibraryManifest(mountId, parsed, text);
        const activeSrc = entrySource(currentSource());
        if (activeSrc?.mountId === mountId) {
          const updatedMount = mountStore.getMount(mountId);
          const targetLp = Object.hasOwn(parsed.files || {}, activeSrc.logicalPath)
            ? activeSrc.logicalPath
            : updatedMount?.activeEntry;
          if (!targetLp) throw new Error(m("The updated manifest has no entry file to display."));
          const rebuilt = await rebuildActiveMount({
            keepDirty: true,
            targetLogicalPath: targetLp,
            silentError: true,
            rejectReboundDirty: true,
          });
          if (!rebuilt) throw new Error(m("The updated manifest could not be rebuilt."));
        }
        return { parsed, text };
      } catch (error) {
        mountStore.restore(storeSnap);
        restoreBuffers(bufferSnap);
        setText(errorBanner, error instanceof Error ? error.message : String(error));
        errorBanner.hidden = false;
        return undefined;
      }
    },
  });

  if (!saved) return null;
  onUpdated?.(saved);
  return saved;
}

/**
 * Open the `Redirect to…` dialog for a netlist `.include` / `.lib` / `ahdl_include` line.
 * Writes strictly into session overrides `overrides[mountId][logicalPath].include[match]`
 * without mutating the underlying manifest or netlist text.
 */
export async function openIncludeRedirectDialog({
  mountId,
  logicalPath,
  matchKey,
  currentTarget = "",
  currentSection = "",
  hasOverride = false,
  targetOptions = [],
  onApplied = null,
}) {
  if (modal()) return null;
  const normKey = normalizeIncludeKey(matchKey);
  if (!normKey) return null;
  const mount = mountStore.getMount(mountId);
  if (!mount) return null;

  const candidates = targetOptions.length
    ? targetOptions
    : Object.keys(mount.manifest?.files || {}).map((lp) => ({
        value: lp,
        label: mount.manifest.files[lp]?.label ? `${lp} — ${mount.manifest.files[lp].label}` : lp,
      }));

  if (!candidates.length) {
    await inform({
      title: m("Redirect Include"),
      paragraphs: [m("No target files are available in this scope to redirect to.")],
    });
    return null;
  }

  const desc = document.createElement("p");
  desc.className = "dialog-note";
  setText(
    desc,
    m`Redirect "${normKey}" in ${logicalPath} for this session only (does not modify the netlist or manifest).`,
  );

  const selectLabel = document.createElement("label");
  selectLabel.className = "dialog-field-label";
  setText(selectLabel, m("Target file"));
  const select = document.createElement("select");
  select.className = "redirect-target-select";
  setAttr(select, "aria-label", m("Target file"));
  const normCurrent = normalizeLogicalPath(currentTarget);
  const hasExact = candidates.some((opt) => opt.value === currentTarget);
  for (const opt of candidates) {
    const o = document.createElement("option");
    o.value = opt.value;
    setText(o, opt.label);
    if (hasExact ? opt.value === currentTarget : normalizeLogicalPath(opt.value) === normCurrent) o.selected = true;
    select.append(o);
  }
  selectLabel.append(select);

  const sectionLabel = document.createElement("label");
  sectionLabel.className = "dialog-field-label";
  setText(sectionLabel, m("Section override (optional; leave blank to preserve)"));
  const sectionInput = document.createElement("input");
  sectionInput.type = "text";
  sectionInput.className = "redirect-section-input";
  setAttr(sectionInput, "placeholder", m("e.g. tt"));
  sectionInput.value = typeof currentSection === "string" ? currentSection : "";
  sectionInput.spellcheck = false;
  sectionLabel.append(sectionInput);

  const footer = [];
  let cleared = false;
  if (hasOverride) {
    const clearBtn = document.createElement("button");
    clearBtn.type = "button";
    clearBtn.className = "redirect-clear-btn";
    setText(clearBtn, m("Clear Override"));
    clearBtn.addEventListener("click", () => {
      cleared = true;
      mountStore.clearIncludeOverride(mountId, logicalPath, normKey);
      clearBtn.closest("dialog")?.close();
    });
    footer.push(clearBtn);
  }

  const result = await form({
    title: m`Redirect "${normKey}"`,
    parts: [desc, selectLabel, sectionLabel],
    focus: select,
    action: tr("Apply Redirect"),
    footer,
    answer: () => {
      const target = select.value;
      if (!target) return undefined;
      const sec = sectionInput.value.trim();
      return { target, section: sec ? sec : undefined };
    },
  });

  if (cleared) {
    if (onApplied) await onApplied({ cleared: true });
    else await rebuildActiveMount({ keepDirty: true });
    return { cleared: true };
  }
  if (!result) return null;

  mountStore.setIncludeOverride(mountId, logicalPath, normKey, result.target, result.section);
  if (onApplied) await onApplied(result);
  else await rebuildActiveMount({ keepDirty: true });
  return result;
}

/**
 * Multi-version subcircuit version picker modal (`bound_candidates.length >= 2`).
 * Lists all candidates with label / logicalPath / definition, defaults to the active primary,
 * supports optional "Remember this choice", and shows a live non-blocking port-mismatch warning.
 */
export async function openSubcktVersionPicker({
  master,
  instanceName,
  candidates,
  mountId = null,
  logicalPath = null,
  primaryPorts = null,
}) {
  if (modal() || !Array.isArray(candidates) || candidates.length < 2) return null;
  const mount = mountId ? mountStore.getMount(mountId) : null;

  const intro = document.createElement("p");
  intro.className = "dialog-note";
  setText(
    intro,
    m`${instanceName} (${master}) has ${candidates.length} bound implementations. Choose which version to open.`,
  );

  const fieldset = document.createElement("fieldset");
  fieldset.className = "subckt-picker-list";
  const legend = document.createElement("legend");
  setText(legend, m("Available versions"));
  fieldset.append(legend);

  const warn = document.createElement("p");
  warn.className = "dialog-warning subckt-port-warning";
  warn.setAttribute("role", "status");
  warn.hidden = true;

  const callerTrust = (mount && logicalPath ? mount.manifest?.files?.[logicalPath]?.trust : null)
    ?? mount?.manifest?.trust
    ?? "local-user";
  const portCache = new Map();
  const resolvePorts = async (candidate) => {
    const key = `${candidate.entry}\0${candidate.definition}`;
    if (portCache.has(key)) return portCache.get(key);
    let ports = null;
    if (mount) {
      const lp = logicalPathFromWorkspace(mount, candidate.entry) ?? normalizeLogicalPath(candidate.entry);
      try {
        const text = await readMountFileText(mount, lp, { callerTrust });
        if (typeof text === "string") ports = extractSubcktPorts(text, candidate.definition);
      } catch {
        ports = null;
      }
    }
    portCache.set(key, ports);
    return ports;
  };

  let basePorts = Array.isArray(primaryPorts) && primaryPorts.length ? primaryPorts : null;
  if (!basePorts && candidates[0]) {
    basePorts = await resolvePorts(candidates[0]);
  }

  let selectedIndex = 0;
  const radios = [];

  const checkPortsFor = async (index) => {
    const chosen = candidates[index];
    if (!chosen || !basePorts) {
      warn.hidden = true;
      return;
    }
    const targetPorts = await resolvePorts(chosen);
    if (selectedIndex !== index) return;
    if (targetPorts && portsDiffer(basePorts, targetPorts)) {
      setText(
        warn,
        m`Port mismatch warning (non-blocking): primary interface has (${basePorts.join(", ")}), while ${chosen.definition} defines (${targetPorts.join(", ")}).`,
      );
      warn.hidden = false;
    } else {
      warn.hidden = true;
    }
  };

  candidates.forEach((cand, index) => {
    const lp = (mount ? logicalPathFromWorkspace(mount, cand.entry) : null) || cand.entry;
    const row = document.createElement("label");
    row.className = "dialog-choice subckt-picker-option";
    row.dataset.index = String(index);
    const input = document.createElement("input");
    input.type = "radio";
    input.name = "subckt-version";
    input.value = String(index);
    input.checked = index === 0;
    input.addEventListener("change", () => {
      selectedIndex = index;
      void checkPortsFor(index);
    });
    const textWrap = document.createElement("span");
    textWrap.className = "subckt-picker-meta";
    const main = document.createElement("strong");
    setText(main, cand.label || cand.definition);
    const detail = document.createElement("span");
    detail.className = "subckt-picker-detail";
    setText(
      detail,
      index === 0
        ? m`${lp} · def: ${cand.definition} (active primary)`
        : m`${lp} · def: ${cand.definition}`,
    );
    append(textWrap, main, detail);
    append(row, input, textWrap);
    fieldset.append(row);
    radios.push(input);
  });

  const rememberRow = document.createElement("label");
  rememberRow.className = "dialog-choice subckt-remember-row";
  const rememberBox = document.createElement("input");
  rememberBox.type = "checkbox";
  rememberBox.className = "subckt-remember-check";
  rememberBox.checked = false;
  rememberBox.disabled = !(mountId && logicalPath);
  append(
    rememberRow,
    rememberBox,
    m("Remember this choice (updates this file's session override and rebuilds parent)"),
  );

  const picked = await form({
    title: m`Choose Implementation of ${master}`,
    parts: [intro, fieldset, warn, rememberRow],
    focus: radios[0],
    action: tr("Open Version"),
    wide: true,
    answer: () => ({
      candidate: candidates[selectedIndex],
      index: selectedIndex,
      remember: Boolean(rememberBox.checked && mountId && logicalPath),
      primaryPorts: basePorts,
    }),
  });
  return picked;
}
