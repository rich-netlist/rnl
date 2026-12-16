import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  assetForPlatform,
  compareSemver,
  extractPortAndKey,
  mergeNoProxy,
  normalizeExecArgs,
  parseSemver,
  parseSha256Sums,
  selectLatestViewerTag,
} from "../../skills/rnl/scripts/panel.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const SCRIPT = path.resolve(HERE, "../../skills/rnl/scripts/panel.mjs");

test("parseSemver handles versions, Windows 4-part versions, and --serve --version lines", () => {
  assert.deepEqual(parseSemver("0.6.6"), { major: 0, minor: 6, patch: 6, prerelease: "", raw: "0.6.6" });
  assert.deepEqual(parseSemver("v0.6.6.0"), { major: 0, minor: 6, patch: 6, prerelease: "", raw: "0.6.6" });
  assert.deepEqual(parseSemver("viewer-v1.2.3"), { major: 1, minor: 2, patch: 3, prerelease: "", raw: "1.2.3" });
  assert.equal(parseSemver("rnl-viewer --serve 0.6.6 (core 0.6.7 7647c57)\n")?.raw, "0.6.6");
  assert.equal(parseSemver("rnl-viewer-local 0.6.6 (core 0.6.7 7647c57)")?.raw, "0.6.6");
  assert.equal(parseSemver("0.6.6-rc.1")?.raw, "0.6.6-rc.1");
  assert.equal(parseSemver(""), null);
  assert.equal(parseSemver("not a version"), null);
});

test("compareSemver orders releases and prereleases", () => {
  assert.ok(compareSemver("0.6.7", "0.6.6") > 0);
  assert.ok(compareSemver("0.6.6", "0.6.5") > 0);
  assert.equal(compareSemver("0.6.6.0", "0.6.6"), 0);
  assert.ok(compareSemver("0.6.6-rc.1", "0.6.6") < 0);
  assert.ok(compareSemver("0.6.6-rc.10", "0.6.6-rc.2") > 0);
  assert.ok(compareSemver("1.0.0", "0.99.99") > 0);
});

test("assetForPlatform picks portable assets and rejects invalid tags", () => {
  const win = assetForPlatform("viewer-v0.6.6", "win32", "x64");
  assert.equal(win.supported, true);
  assert.equal(win.kind, "zip");
  assert.equal(win.asset, "RNL-Viewer-0.6.6-with-packages-windows-x64.zip");

  const lin = assetForPlatform("viewer-v0.6.6", "linux", "x64");
  assert.equal(lin.supported, true);
  assert.equal(lin.kind, "tgz");
  assert.equal(lin.asset, "rnl-viewer-local-0.6.6-linux-x86_64-with-packages.tar.gz");

  const mac = assetForPlatform("viewer-v0.6.6", "darwin", "arm64");
  assert.equal(mac.supported, false);
  assert.equal(mac.reason, "manual-install-required");
  assert.equal(mac.asset, "RNL-Viewer-0.6.6-with-packages-macos-arm64.dmg");

  const other = assetForPlatform("viewer-v0.6.6", "linux", "arm64");
  assert.equal(other.supported, false);
  assert.equal(other.reason, "unsupported-platform");

  assert.throws(() => assetForPlatform("core-v0.6.7", "win32", "x64"));
  assert.throws(() => assetForPlatform("viewer-v0.6.6/../x", "win32", "x64"));
});

test("parseSha256Sums matches unique entries and rejects missing or duplicate ones", () => {
  const sum = "a".repeat(64);
  const other = "b".repeat(64);
  const text = `${other}  other.zip\r\n${sum.toUpperCase()}  ./RNL-Viewer-0.6.6-with-packages-windows-x64.zip\r\n`;
  assert.equal(parseSha256Sums(text, "RNL-Viewer-0.6.6-with-packages-windows-x64.zip"), sum);
  assert.equal(parseSha256Sums(`${sum} *foo.tar.gz\n`, "foo.tar.gz"), sum);
  assert.throws(() => parseSha256Sums(text, "missing.zip"));
  assert.throws(() => parseSha256Sums(`${sum}  dup.zip\n${other}  dup.zip\n`, "dup.zip"));
});

test("extractPortAndKey parses loopback URLs and panel header lines and rejects non-loopback hosts", () => {
  assert.deepEqual(
    extractPortAndKey("http://127.0.0.1:45123/?shell=panel&lang=zh-CN#k=abcdef123456\npanel: port=45123 key=abcdef123456\n"),
    { port: 45123, key: "abcdef123456" },
  );
  assert.deepEqual(
    extractPortAndKey("http://localhost:8080/?shell=panel#k=ABCDEF_1234-"),
    { port: 8080, key: "ABCDEF_1234-" },
  );
  assert.deepEqual(
    extractPortAndKey("panel: port=9001 key=0123456789abcdef"),
    { port: 9001, key: "0123456789abcdef" },
  );
  assert.deepEqual(extractPortAndKey("http://127.0.0.1:9002/?shell=panel"), { port: 9002, key: null });
  assert.throws(() => extractPortAndKey("https://127.0.0.1:9002/?shell=panel#k=0123456789"));
  assert.throws(() => extractPortAndKey("http://example.com:9002/?shell=panel#k=0123456789"));
  assert.throws(() => extractPortAndKey("http://127.0.0.1:9002/?shell=panel#k=short"));
});

test("normalizeExecArgs promotes only known numeric/array keys with valid JSON", () => {
  assert.deepEqual(
    normalizeExecArgs([
      { flag: "--arg", value: "name=#M1" },
      { flag: "--arg", value: "text=123" },
      { flag: "--arg", value: "factor=2" },
      { flag: "--arg", value: "zoom=1.5" },
      { flag: "--arg", value: "center=[10,15]" },
      { flag: "--arg", value: "bounds=[0,0,100,50]" },
      { flag: "--arg", value: "offset=0" },
      { flag: "--arg", value: "limit=null" },
      { flag: "--arg", value: "factor=not-json" },
      { flag: "--arg", value: "zoom=1e999" },
      { flag: "--json", value: "custom={\"a\":1}" },
    ]),
    [
      "--arg", "name=#M1",
      "--arg", "text=123",
      "--json", "factor=2",
      "--json", "zoom=1.5",
      "--json", "center=[10,15]",
      "--json", "bounds=[0,0,100,50]",
      "--json", "offset=0",
      "--json", "limit=null",
      "--arg", "factor=not-json",
      "--arg", "zoom=1e999",
      "--json", "custom={\"a\":1}",
    ],
  );
  assert.throws(() => normalizeExecArgs([{ flag: "--arg", value: "missing-equals" }]));
});

test("mergeNoProxy appends loopback hosts without duplicating or overriding wildcard", () => {
  assert.equal(mergeNoProxy({}).NO_PROXY, "127.0.0.1,localhost");
  assert.equal(mergeNoProxy({ no_proxy: "LOCALHOST,internal.test" }).NO_PROXY, "LOCALHOST,internal.test,127.0.0.1");
  assert.equal(mergeNoProxy({ NO_PROXY: "*" }).no_proxy, "*");
});

test("selectLatestViewerTag ignores core/spec tags, drafts, and prereleases", () => {
  const tag = selectLatestViewerTag([
    { tag_name: "core-v0.6.7", draft: false, prerelease: false },
    { tag_name: "spec-0.4-r4", draft: false, prerelease: false },
    { tag_name: "viewer-v0.7.0", draft: true, prerelease: false },
    { tag_name: "viewer-v0.6.8-rc.1", draft: false, prerelease: true },
    { tag_name: "viewer-v0.6.5", draft: false, prerelease: false },
    { tag_name: "viewer-v0.6.10", draft: false, prerelease: false },
    { tag_name: "viewer-v0.6.6", draft: false, prerelease: false },
  ]);
  assert.equal(tag, "viewer-v0.6.10");
});

test("CLI --help prints usage and exits 0; --key on argv is rejected", () => {
  const help = spawnSync(process.execPath, [SCRIPT, "--help"], { encoding: "utf8", windowsHide: true });
  assert.equal(help.status, 0);
  assert.match(help.stdout, /usage: node scripts\/panel\.mjs/);

  const bad = spawnSync(process.execPath, [SCRIPT, "pull", "--port", "1234", "--key", "secret1234"], {
    encoding: "utf8",
    windowsHide: true,
  });
  assert.equal(bad.status, 2);
  const payload = JSON.parse(bad.stdout);
  assert.equal(payload.ok, false);
  assert.match(payload.error, /RNL_PANEL_KEY/);
  assert.doesNotMatch(bad.stdout, /secret1234/);

  const oldTag = spawnSync(process.execPath, [SCRIPT, "install", "--tag", "viewer-v0.6.5"], {
    encoding: "utf8",
    windowsHide: true,
  });
  assert.equal(oldTag.status, 2);
  assert.match(JSON.parse(oldTag.stdout).error, /below minimum/);

  const missingFile = spawnSync(process.execPath, [SCRIPT, "push", path.join(HERE, "does-not-exist.sp")], {
    encoding: "utf8",
    windowsHide: true,
  });
  assert.equal(missingFile.status, 1);
  assert.equal(JSON.parse(missingFile.stdout).code, "not-found");
});
