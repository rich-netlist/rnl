// package.json: the files it offers the viewer for are those the core lists (formats.mjs), with the core the web viewer's
// build has (apps/web/dist/core); its strings are in package.nls.json; and the extension's id is written in one place.
//
//   node --test apps/vscode/test/unit/

import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

import { coreFormats, manifestParts, viewerSuffixes, withParts } from "../../formats.mjs";

const here = fileURLToPath(new URL("../..", import.meta.url));
const manifest = JSON.parse(readFileSync(join(here, "package.json"), "utf8"));
const core = join(here, "..", "web", "dist", "core");

test("the files offered are those the core lists, of the formats of netlists and packages", { skip: !existsSync(join(core, "core.js")) && "no web build" }, async () => {
  const suffixes = viewerSuffixes(await coreFormats(core));
  assert.ok(suffixes.includes("sp") && suffixes.includes("scs") && suffixes.includes("rnl"));
  assert.ok(!suffixes.includes("va"), "text is not offered");
  assert.deepEqual(withParts(manifest, manifestParts(suffixes)), manifest, "run node apps/vscode/formats.mjs --write");
});

test("every string of package.json is in package.nls.json", () => {
  const nls = JSON.parse(readFileSync(join(here, "package.nls.json"), "utf8"));
  const keys = [...JSON.stringify(manifest).matchAll(/"%([^%"]+)%"/g)].map((m) => m[1]);
  assert.ok(keys.length > 0);
  for (const key of keys) assert.equal(typeof nls[key], "string", key);
});

test("the extension is a universal one of the workspace, with its id in package.json alone", () => {
  assert.deepEqual(manifest.extensionKind, ["workspace"]);
  assert.equal(`${manifest.publisher}.${manifest.name}`, "rich-netlist.rnl-viewer");
  assert.equal(manifest.contributes.customEditors[0].priority, "option");
  const desktop = readFileSync(join(here, "..", "desktop", "Cargo.toml"), "utf8").match(/^version = "(.*)"/m)[1];
  assert.equal(manifest.version, desktop, "the extension's version is the Viewer's");
});
