import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { libraryZip } from "../../../viewer-ui/zip.js";
import { englishCatalogs, translatedCatalog, translatedLocales, verifyVsixCatalogs } from "../../l10n-catalogs.mjs";

const here = new URL("../../", import.meta.url);
const read = (name) => readFileSync(new URL(name, here), "utf8");
const manifest = JSON.parse(read("package.json"));

function checkEntries(file, entries) {
  assert.ok(entries && typeof entries === "object" && !Array.isArray(entries), file);
  for (const [key, text] of Object.entries(entries)) {
    assert.ok(typeof text === "string" && text.trim(), `${file} has no text for ${key}`);
  }
  return entries;
}

const catalog = (file) => checkEntries(file, JSON.parse(read(file)));
const placeholders = (text) => (text.match(/\{\d+\}/g) ?? []).sort();

/** Check a translated catalog against its English source: missing keys are allowed and fall back to English (decision 0015). */
function verifyTranslatedCatalog(file, entries, english, base) {
  checkEntries(file, entries);
  const unknown = Object.keys(entries).filter((key) => !Object.hasOwn(english, key));
  assert.deepEqual(unknown, [], `${file} has keys not in ${base}: ${unknown.join(", ")}`);
  for (const [key, text] of Object.entries(entries)) {
    assert.deepEqual(placeholders(text), placeholders(english[key]), `${file} changes the placeholders for ${key}`);
  }
}

test("the English manifest catalog covers every localized contribution", () => {
  assert.equal(manifest.l10n, "./l10n");
  const references = new Set([...JSON.stringify(manifest).matchAll(/"%([^%"]+)%"/g)].map((match) => match[1]));
  const { commands, configuration, customEditors } = manifest.contributes;
  const visible = [manifest.displayName, manifest.description, configuration.title, manifest.capabilities.untrustedWorkspaces.description,
    ...commands.flatMap(({ category, title }) => [category, title]), ...customEditors.map(({ displayName }) => displayName),
    ...Object.values(configuration.properties).map(({ markdownDescription, description }) => markdownDescription ?? description)];
  for (const value of visible) assert.match(value, /^%[^%]+%$/);
  assert.deepEqual(Object.keys(catalog(englishCatalogs[0])).sort(), [...references].sort());
});

test("the English runtime catalog covers all literal host messages", () => {
  const messages = new Set();
  for (const file of readdirSync(new URL("src/", here)).filter((name) => name.endsWith(".mjs"))) {
    const source = read(`src/${file}`);
    for (const call of source.matchAll(/\b(?:vscode\.l10n\.t|this\.translate|translate)\(\s*/g)) {
      const literal = /^("(?:[^"\\]|\\.)*")\s*[,)]/.exec(source.slice(call.index + call[0].length));
      assert.ok(literal, `${file} must pass a string literal to its translator`);
      messages.add(JSON.parse(literal[1]));
    }
  }
  const english = catalog(englishCatalogs[1]);
  assert.deepEqual(Object.keys(english).sort(), [...messages].sort());
  for (const key of messages) assert.equal(english[key], key);
});

test("translated catalogs have valid entries and matching placeholders, allowing missing keys to fall back to English", () => {
  for (const base of englishCatalogs) {
    const english = catalog(base);
    for (const locale of translatedLocales) {
      const file = translatedCatalog(base, locale);
      verifyTranslatedCatalog(file, catalog(file), english, base);
    }
  }
  const sample = { "Open": "打开", "Cannot show {0}.": "Cannot show {0}." };
  verifyTranslatedCatalog("partial.json", { "Cannot show {0}.": "无法显示 {0}。" }, sample, "bundle.l10n.json");
  assert.throws(() => verifyTranslatedCatalog("empty.json", { "Open": "   " }, sample, "bundle.l10n.json"), /has no text for Open/);
  assert.throws(() => verifyTranslatedCatalog("unknown.json", { "Extra": "多出" }, sample, "bundle.l10n.json"), /keys not in bundle\.l10n\.json: Extra/);
  assert.throws(() => verifyTranslatedCatalog("bad.json", { "Cannot show {0}.": "无法显示。" }, sample, "bundle.l10n.json"), /changes the placeholders/);
});

test("the VSIX check requires both kinds of catalog for all eight languages", async () => {
  const locales = ["", ".de", ".es", ".fr", ".ja", ".ko", ".zh-cn", ".zh-tw"];
  const catalogs = locales.flatMap((suffix) => [`package.nls${suffix}.json`, `l10n/bundle.l10n${suffix}.json`]);
  const pack = async (files) => new Uint8Array(await (await libraryZip(files.map((file) => ({
    path: `extension/${file}`, read: () => "{}",
  })), { named: true })).arrayBuffer());
  assert.equal(catalogs.length, 16);
  verifyVsixCatalogs(await pack(catalogs));
  const missing = await pack(catalogs.slice(0, -1));
  assert.throws(() => verifyVsixCatalogs(missing), /missing localization catalogs: l10n\/bundle\.l10n\.zh-tw\.json/);
});
