// Before the tests: build the rnl command, write the fixtures into a temporary directory and serve
// them with the page. The tests find the server at RNL_VIEWER_URL and the rnl command at RNL_BIN,
// which the workers inherit.

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { buildRnl, writeFixtures } from "./fixtures.js";
import { serve } from "./server.js";

export default async function globalSetup() {
  // Embed tests exercise the real web core and need no native CLI or fake-shell fixtures.
  const specs = process.argv.filter((arg) => /\.spec\.js(:\d+)*$/.test(arg));
  if (specs.length && specs.every((spec) => /(?:embed|api)\.spec\.js/.test(spec))) return;
  const { RNL_BIN, RNL_FIXTURES_DIR } = process.env;
  const prebuilt = RNL_BIN && RNL_FIXTURES_DIR;
  let dir;
  if (prebuilt) {
    fs.accessSync(RNL_BIN, fs.constants.X_OK);
    if (!fs.statSync(RNL_BIN).isFile() || !fs.statSync(RNL_FIXTURES_DIR).isDirectory()) {
      throw new Error("Expected an executable RNL_BIN and a directory of fixtures");
    }
    // serve() only reads fixtures. The caller owns this directory.
    dir = path.resolve(RNL_FIXTURES_DIR);
    process.env.RNL_BIN = path.resolve(RNL_BIN);
  } else {
    dir = fs.mkdtempSync(path.join(os.tmpdir(), "rnl-viewer-"));
    process.env.RNL_BIN = buildRnl();
    writeFixtures(process.env.RNL_BIN, dir);
  }
  const server = await serve(dir);
  process.env.RNL_VIEWER_URL = server.url;
  return async () => {
    await server.close();
    if (!prebuilt) fs.rmSync(dir, { recursive: true, force: true });
  };
}
