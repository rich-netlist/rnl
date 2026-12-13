// package.json: the files it offers the viewer for are those the core lists (formats.mjs), with the core the web viewer's
// build has (apps/web/dist/core); the extension's id is written in one place.
//
//   node --test apps/vscode/test/unit/

import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

import { coreFormats, manifestParts, viewerSuffixes, withParts } from "../../formats.mjs";
import { openFileFilters } from "../../src/entry-points.mjs";

const here = fileURLToPath(new URL("../..", import.meta.url));
const manifest = JSON.parse(readFileSync(join(here, "package.json"), "utf8"));
const core = join(here, "..", "web", "dist", "core");

test("the files offered are those the core lists, of the formats of netlists and packages", { skip: !existsSync(join(core, "core.js")) && "no web build" }, async () => {
  const formats = await coreFormats(core);
  const suffixes = viewerSuffixes(formats);
  const [preferred, all] = Object.values(openFileFilters(formats, (text) => text));
  assert.deepEqual(preferred, [...formats.list.flatMap((format) => format.listed), "rnl.lib.json"]);
  assert.deepEqual(all, ["*"]);
  assert.ok(suffixes.includes("sp") && suffixes.includes("scs") && suffixes.includes("rnl"));
  assert.ok(!suffixes.includes("va"), "text is not offered");
  assert.deepEqual(withParts(manifest, manifestParts(suffixes)), manifest, "run node apps/vscode/formats.mjs --write");
});

test("only library names offer the viewer for JSON", () => {
  const { customEditors, menus } = manifest.contributes;
  const patterns = customEditors[0].selector.map((s) => s.filenamePattern).filter((s) => s.endsWith(".json"));
  assert.deepEqual(patterns, ["rnl.lib.json", "?*.rnl.lib.json", "rnl-library.json"]);
  for (const menu of ["editor/title", "explorer/context"]) {
    const pattern = new RegExp(menus[menu][0].when.match(/resourceFilename =~ \/(.+?)\/i/)[1], "i");
    for (const name of ["rnl.lib.json", "devices.rnl.lib.json", "rnl-library.json"]) assert.ok(pattern.test(name));
    for (const name of ["config.json", "library.json", "demo.lib.json", "notrnl.lib.json", "copy.rnl-library.json",
      "demo.rnl.lib.json.json", "rnl-library.json.bak"]) assert.ok(!pattern.test(name));
  }
});

test("the extension is a universal one of the workspace, with its id in package.json alone", () => {
  assert.deepEqual(manifest.extensionKind, ["workspace"]);
  assert.equal(`${manifest.publisher}.${manifest.name}`, "rich-netlist.rnl-viewer");
  assert.equal(manifest.contributes.customEditors[0].priority, "option");
  const desktop = readFileSync(join(here, "..", "desktop", "Cargo.toml"), "utf8").match(/^version = "(.*)"/m)[1];
  assert.equal(manifest.version, desktop, "the extension's version is the Viewer's");
});
