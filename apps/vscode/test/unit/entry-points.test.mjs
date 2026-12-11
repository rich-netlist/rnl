import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { test } from "node:test";

import { allowedFile, droppedFile, externalPage, uriFile } from "../../src/entry-points.mjs";
import { Roots } from "../../src/roots.mjs";

test("open links take one decoded file name literally and accept only the open route", () => {
  const file = path.resolve("a # & + %.sp");
  const uri = { scheme: "vscode", authority: "rich-netlist.rnl-viewer", path: "/open", fragment: "", query: `file=${file}` };
  const parse = (changes) => uriFile({ ...uri, ...changes }, uri.scheme, uri.authority);
  assert.equal(parse({}), file);
  assert.throws(() => parse({ path: "/run" }), /open link/);
  assert.throws(() => parse({ query: "file=relative.sp" }), /absolute/);
  assert.throws(() => parse({ fragment: "extra" }), /open link/);
  assert.equal(droppedFile(`# comment\r\n${pathToFileURL(file)}\r\n`), file);
  assert.throws(() => droppedFile("https://example.test/top.sp"), /file on disk/);
  assert.equal(externalPage("https://example.test/help"), "https://example.test/help");
  assert.throws(() => externalPage(pathToFileURL(file).href), /Only HTTP and HTTPS/);
});

test("external paths require an existing grant before and after link resolution", async () => {
  const tmp = realpathSync.native(mkdtempSync(path.join(tmpdir(), "rnl-entry-")));
  try {
    const root = path.join(tmp, "workspace");
    const outside = path.join(tmp, "outside");
    mkdirSync(root);
    mkdirSync(outside);
    writeFileSync(path.join(root, "top.sp"), "* top\n");
    writeFileSync(path.join(outside, "top.sp"), "* outside\n");
    writeFileSync(path.join(root, ".hidden.sp"), "* hidden\n");
    symlinkSync(outside, path.join(root, "link"), process.platform === "win32" ? "junction" : "dir");
    const roots = new Roots();
    await roots.allow(root);
    assert.equal(await allowedFile(path.join(root, "top.sp"), roots), path.join(root, "top.sp"));
    for (const file of [path.join(root, ".hidden.sp"), path.join(root, "link", "top.sp"), path.join(outside, "top.sp")]) {
      await assert.rejects(allowedFile(file, roots), /can already read|may read/);
    }
    const next = roots.copy();
    await next.allow(outside);
    assert.deepEqual(roots.list(), [root]);
    assert.equal(await allowedFile(path.join(outside, "top.sp"), next), path.join(outside, "top.sp"));
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
});
