// Build the VS Code extension into apps/vscode/dist/, which git ignores, and with --package make its .vsix:
//
//   node apps/vscode/build.mjs [--no-web] [--no-core] [--packages DIR] [--package [OUT.vsix]]
//
// - the web viewer's page (`node apps/web/build.mjs`, with the solver; --no-web takes apps/web/dist as it is, --no-core
//   passes --no-core on) in dist/page/, with a bundle of each of its Workers beside it: core/worker.bundle.js, the core's
//   Worker with core.js and packages.js in one module, and solver-worker.bundle.js, the solver's with solver.js, each with
//   the address of its WebAssembly written as `"__RNL_WASM__"`, for the page to start them from blobs in a webview
//   (apps/viewer-ui/shells/worker-sources.js); the address is checked to be there exactly once;
// - the host, src/extension.mjs and what it imports, in one CommonJS module, dist/extension.js;
// - the public packages, with --packages, a folder as scripts/bundle_packages.py writes it, in dist/public-packages/;
// - the icon, dist/icon.png, and the licence, LICENSE.txt, the desktop viewer's (apps/desktop/LICENSE.txt).
//
// --package then makes the .vsix with vsce (apps/vscode/node_modules, `npm ci` there first), by default
// apps/vscode/rnl-viewer-VERSION.vsix.

import { build } from "esbuild";
import { execFileSync } from "node:child_process";
import { copyFileSync, cpSync, existsSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { verifyVsixCatalogs } from "./l10n-catalogs.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "..", "..");
const usage = "usage: node apps/vscode/build.mjs [--no-web] [--no-core] [--packages DIR] [--package [OUT.vsix]]";

let web = true;
let core = true;
let packages = null;
let vsix = null;
const args = process.argv.slice(2);
for (let k = 0; k < args.length; k++) {
  const arg = args[k];
  if (arg === "--no-web") web = false;
  else if (arg === "--no-core") core = false;
  else if (arg === "--packages" && k + 1 < args.length) packages = resolve(args[++k]);
  else if (arg === "--package") vsix = k + 1 < args.length && !args[k + 1].startsWith("--") ? resolve(args[++k]) : "";
  else {
    console.error(usage);
    process.exit(2);
  }
}

const out = join(here, "dist");
const page = join(out, "page");
const site = join(root, "apps", "web", "dist");

if (web) execFileSync(process.execPath, [join(root, "apps", "web", "build.mjs"), ...(core ? [] : ["--no-core"])], { stdio: "inherit" });
if (!existsSync(join(site, "index.html"))) throw new Error(`${site} has no web viewer: build it with node apps/web/build.mjs`);

rmSync(out, { recursive: true, force: true });
cpSync(site, page, { recursive: true });

/**
 * Bundle the Worker `entry` of the page into `bundle`, with `wasm`, the expression of its WebAssembly's address, written
 * as the placeholder the page fills in: there exactly once.
 */
async function bundleWorker(entry, bundle, wasm) {
  const result = await build({ entryPoints: [entry], bundle: true, format: "esm", platform: "browser", write: false, external: ["node:*"], logLevel: "warning" });
  const text = result.outputFiles[0].text;
  const found = text.split(wasm).length - 1;
  if (found !== 1) throw new Error(`${entry}: the address of its WebAssembly, ${wasm}, is there ${found} times, not once`);
  writeFileSync(bundle, text.replace(wasm, '"__RNL_WASM__"'));
}

await bundleWorker(join(page, "core", "worker.js"), join(page, "core", "worker.bundle.js"), 'new URL("./rnl_runtime_wasm.wasm", import.meta.url)');
if (existsSync(join(page, "solver-worker.js"))) {
  await bundleWorker(join(page, "solver-worker.js"), join(page, "solver-worker.bundle.js"), 'new URL("./core/rnl_solver_wasm.wasm", import.meta.url)');
} else {
  console.warn("the web viewer was built without the solver: the extension cannot solve");
}

await build({
  entryPoints: [join(here, "src", "extension.mjs")],
  bundle: true,
  format: "cjs",
  platform: "node",
  target: "node20",
  external: ["vscode"],
  outfile: join(out, "extension.js"),
  logLevel: "warning",
});

if (packages) {
  if (!existsSync(join(packages, "public-packages.json"))) throw new Error(`${packages} has no public-packages.json: is it a folder of public packages?`);
  cpSync(packages, join(out, "public-packages"), { recursive: true });
}
copyFileSync(join(root, "apps", "desktop", "icons", "128x128@2x.png"), join(out, "icon.png"));
copyFileSync(join(root, "apps", "desktop", "LICENSE.txt"), join(here, "LICENSE.txt"));

const { version } = JSON.parse(readFileSync(join(here, "package.json"), "utf8"));
console.log(`the extension ${version} is in ${out}`);

if (vsix !== null) {
  const to = vsix || join(here, `rnl-viewer-${version}.vsix`);
  const vsce = join(here, "node_modules", "@vscode", "vsce", "vsce");
  execFileSync(process.execPath, [vsce, "package", "--no-dependencies", "--out", to], { cwd: here, stdio: "inherit" });
  verifyVsixCatalogs(readFileSync(to));
  console.log(`packaged ${to}`);
}
