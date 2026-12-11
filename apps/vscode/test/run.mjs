// The extension in VS Code: started on a workspace of its own, with a netlist and the files it includes, and driven from
// inside VS Code (test/suite/index.cjs), where its pages tell what they show (src/page.mjs `PROBE`, in VS Code's test mode
// only). Build it first (node apps/vscode/build.mjs).
//
//   node apps/vscode/test/run.mjs
//
// RNL_VSCODE_EXE names a VS Code to run (its Code.exe or code); else RNL_VSCODE_VERSION ("stable" by default), which
// @vscode/test-electron downloads into apps/vscode/.vscode-test. Each run has its own user data and extensions folders,
// in a temporary folder that is removed after, and no other extension.

import { runTests } from "@vscode/test-electron";
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const extension = join(here, "..");
if (!existsSync(join(extension, "dist", "extension.js"))) throw new Error("build the extension first: node apps/vscode/build.mjs");

const work = realpathSync.native(mkdtempSync(join(tmpdir(), "rnl-vscode-test-")));
const workspace = join(work, "workspace");
const packages = join(work, "public-packages");
const files = {
  "proj/sim/top.sp": [
    "* A top level",
    ".include extra.inc",
    ".include ../models/m.inc",
    "R1 a b 1k",
    "R2 b 0 1k",
    '* @RNL(type="header") { @VERSION("0.4") }',
    '* @RNL { #R1 @PLACE(0, 0); #R2 @PLACE(9, 0) }',
    ".end",
    "",
  ].join("\n"),
  "proj/sim/extra.inc": "* beside\nR9 c 0 1k\n",
  "proj/models/m.inc": "* a model\n",
};
for (const [path, text] of Object.entries(files)) {
  mkdirSync(dirname(join(workspace, path)), { recursive: true });
  writeFileSync(join(workspace, path), text);
}

try {
  mkdirSync(join(packages, "acme", "1.0"), { recursive: true });
  writeFileSync(join(packages, "public-packages.json"), JSON.stringify({ packages: [{ name: "acme", version: "1.0", kind: "extension" }] }));
  writeFileSync(join(packages, "acme", "1.0", "acme.rnl"),
    '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="acme", version="1.0") }\n@RNL { $acme = @DEFINE-STYLE(linewidth=1) {} }\n');
  await runTests({
    ...(process.env.RNL_VSCODE_EXE ? { vscodeExecutablePath: process.env.RNL_VSCODE_EXE } : { version: process.env.RNL_VSCODE_VERSION || "stable" }),
    extensionDevelopmentPath: extension,
    extensionTestsPath: join(here, "suite", "index.cjs"),
    extensionTestsEnv: { RNL_TEST_WORKSPACE: workspace, RNL_TEST_PACKAGES: packages },
    launchArgs: [
      workspace,
      "--disable-extensions",
      "--disable-workspace-trust",
      "--skip-welcome",
      "--skip-release-notes",
      "--user-data-dir", join(work, "user-data"),
      "--extensions-dir", join(work, "extensions"),
    ],
  });
} finally {
  rmSync(work, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 });
}
