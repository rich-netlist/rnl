// The files the extension offers the viewer for, from the core's formats: the suffixes every viewer lists
// (crates/rnl-view/src/formats.rs `listed`) of the formats that read a netlist or a package, not of text. package.json
// names them twice, as the custom editor's selector and in the `when` of its menus; this checks that it names them as the
// core lists them, and with --write writes them there.
//
//   node apps/vscode/formats.mjs [--write] [CORE]
//
// CORE is the folder of the core as the web viewer's build has it (apps/web/dist/core, the default), or the binding's
// (bindings/runtime-wasm/dist).

import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));

/** The suffixes the viewer is offered for, by the core's list of formats (`formats` of a formats request). */
export function viewerSuffixes(formats) {
  const suffixes = [];
  for (const format of formats.list) {
    if (format.name === "text") continue;
    for (const suffix of format.listed) if (!suffixes.includes(suffix)) suffixes.push(suffix);
  }
  return suffixes;
}

/** What package.json says of them: the selector of the custom editor, and the `when` of the menus. */
export function manifestParts(suffixes) {
  // Offer the editor for library names without associating it with JSON in general.
  const libraries = ["rnl.lib.json", "?*.rnl.lib.json", "rnl-library.json"];
  return {
    selector: [...suffixes.map((s) => `*.${s}`), ...libraries].map((filenamePattern) => ({ filenamePattern })),
    when: `(resourceExtname =~ /^\\.(${suffixes.join("|")})$/i || resourceFilename =~ /^(rnl-library|(.+\\.)?rnl\\.lib)\\.json$/i)`,
  };
}

/** The core's formats, by the core in `core`. */
export async function coreFormats(core) {
  const { loadCore } = await import(pathToFileURL(join(core, "core.js")).href);
  const loaded = await loadCore(pathToFileURL(join(core, "rnl_runtime_wasm.wasm")));
  return loaded.formats({ formats: {} });
}

/** package.json with `parts` written in: the selector, and the `when` of each menu item of the viewer's commands. */
export function withParts(manifest, parts) {
  const next = structuredClone(manifest);
  next.contributes.customEditors[0].selector = parts.selector;
  for (const [menu, items] of Object.entries(next.contributes.menus)) {
    // (the button of an editor's title: on a text editor of such a file, not on the viewer itself)
    const when = menu === "editor/title" ? `${parts.when} && activeEditor == workbench.editors.files.textFileEditor` : parts.when;
    for (const item of items) if (item.command?.startsWith("rnl.openInViewer")) item.when = when;
  }
  return next;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2);
  const write = args.includes("--write");
  const core = resolve(args.find((a) => !a.startsWith("--")) ?? join(here, "..", "web", "dist", "core"));
  const file = join(here, "package.json");
  const manifest = JSON.parse(readFileSync(file, "utf8"));
  const next = withParts(manifest, manifestParts(viewerSuffixes(await coreFormats(core))));
  const text = `${JSON.stringify(next, null, 2)}\n`;
  if (write) {
    writeFileSync(file, text);
    console.log(`package.json names ${next.contributes.customEditors[0].selector.length} file patterns`);
  } else if (text !== readFileSync(file, "utf8").replace(/\r\n/g, "\n")) {
    console.error("package.json does not name the suffixes the core lists: run node apps/vscode/formats.mjs --write");
    process.exit(1);
  } else {
    console.log("package.json names the suffixes the core lists");
  }
}
