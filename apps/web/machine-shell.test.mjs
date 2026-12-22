import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import { test } from "node:test";

// Stub only the browser/WASM sibling modules so `machine.js` and `server-files.js` can be tested
// directly in Node before `apps/web/build.mjs` populates `apps/web/dist/core/`.
const STUBS = new Map([
  ["./web.js", `
    export const useBundledPackages = () => {};
    export const packWindowSession = async (v) => v;
    export const unpackWindowSession = (v) => v;
    export const solvedCopySnapshot = () => null;
    export default {
      poolItem: (source) => ({ path: source.path, name: source.name, source }),
      sourceForFile: () => null,
      sourceForPath: () => null,
      commentNames: async () => ({ names: ["web-sidecar.comment.rnl"], caseless: false }),
      confirmCommentFile: async () => false,
      createFile: async () => {},
      initialSession: async () => null,
      solve: async () => ({ solve_id: "s1", report: { one_file: false } }),
    };
  `],
  ["../core/client.js", `
    export const decodeText = (bytes) => new TextDecoder().decode(bytes);
  `],
  ["../dialog.js", `
    export const offer = async () => true;
    export const ask = async () => null;
    export const choose = async () => null;
    export const decide = async () => null;
    export const inform = async () => {};
    export const form = async () => null;
    export const modal = () => null;
  `],
  ["./dialog.js", `
    export const offer = async () => true;
    export const ask = async () => null;
    export const choose = async () => null;
    export const decide = async () => null;
    export const inform = async () => {};
    export const form = async () => null;
    export const modal = () => null;
  `],
  ["../incoming.js", `
    export const sayListedInPart = () => {};
    export const listedSuffixes = async () => ({ entries: ["sp", "scs"], parts: ["inc", "rnl"] });
    export const suffix = (name) => {
      const i = name.lastIndexOf(".");
      return i > 0 ? name.slice(i + 1).toLowerCase() : "";
    };
  `],
  ["./incoming.js", `
    export const sayListedInPart = () => {};
    export const listedSuffixes = async () => ({ entries: ["sp", "scs"], parts: ["inc", "rnl"] });
    export const suffix = (name) => {
      const i = name.lastIndexOf(".");
      return i > 0 ? name.slice(i + 1).toLowerCase() : "";
    };
  `],
  ["../state.js", `export const doc = null;`],
  ["../edits.js", `
    export const dirtyPaths = () => [];
    export const unappliedPaths = () => [];
    export const physicalKeyOfBuffer = () => null;
  `],
  ["../i18n.js", `
    export const m = (s, ...vals) => Array.isArray(s) ? String.raw({ raw: s }, ...vals) : String(s);
    export const tr = (s) => String(s);
    export const locale = () => "en";
    export const uiLanguages = () => [];
    export const setText = () => {};
    export const setAttr = () => {};
    export const append = () => {};
  `],
  ["./i18n.js", `
    export const m = (s, ...vals) => Array.isArray(s) ? String.raw({ raw: s }, ...vals) : String(s);
    export const tr = (s) => String(s);
    export const locale = () => "en";
    export const uiLanguages = () => [];
    export const setText = () => {};
    export const setAttr = () => {};
    export const append = () => {};
  `],
]);

registerHooks({
  resolve(specifier, context, nextResolve) {
    if (STUBS.has(specifier) && context.parentURL?.includes("/apps/viewer-ui/")) {
      return { shortCircuit: true, url: `rnl-stub:${encodeURIComponent(specifier)}` };
    }
    return nextResolve(specifier, context);
  },
  load(url, context, nextLoad) {
    if (url.startsWith("rnl-stub:")) {
      const key = decodeURIComponent(url.slice("rnl-stub:".length));
      return { shortCircuit: true, format: "module", source: STUBS.get(key) };
    }
    return nextLoad(url, context);
  },
});

const { isOpenManifestName } = await import("../viewer-ui/server-files.js");
const { isAllowedCommentFolder, machineShell, normalizeAllowedDir } = await import("../viewer-ui/shells/machine.js");

function makeHarness({ session = { initial: [], home: "/work", allowed: [] }, apiHandler, fileHandler } = {}) {
  const calls = [];
  const machine = {
    async api(route, request = {}) {
      calls.push({ route, request });
      if (route === "api/session") return session;
      if (route === "api/public-packages") return { packages: [], dirs: [] };
      if (route === "api/settings") return { path: "/settings.json", values: {} };
      if (apiHandler) return apiHandler(route, request);
      throw new Error(`Unexpected api route: ${route}`);
    },
    async file(path, again) {
      if (fileHandler) return fileHandler(path, again);
      return { bytes: new TextEncoder().encode("* test\n.end\n").buffer, path };
    },
    async encodeLike(_path, text) {
      return new TextEncoder().encode(text);
    },
    async choose() {
      return null;
    },
  };
  return { machine, calls };
}

test("isOpenManifestName matches Format 2 and Format 3 manifest JSON names without exposing ordinary JSON", () => {
  for (const name of [
    "rnl.json",
    "circuit.rnl.json",
    "a.b.rnl.json",
    "RNL.JSON",
    "Top.RNL.JSON",
    "rnl.lib.json",
    "devices.rnl.lib.json",
    "rnl-library.json",
  ]) {
    assert.equal(isOpenManifestName(name), true, name);
  }
  for (const name of [
    "settings.json",
    "package.json",
    "myrnl.json",
    "myrnl.lib.json",
    "rnl.json.bak",
    "rnl-library.lib.json",
    "notes.txt",
  ]) {
    assert.equal(isOpenManifestName(name), false, name);
  }
});

test("isAllowedCommentFolder matches Roots::check segment boundaries, Windows drives, hidden subdirs, and fallback", () => {
  assert.equal(normalizeAllowedDir("/D:/Work/Proj/"), "/d:/Work/Proj");
  assert.equal(normalizeAllowedDir("D:\\Work\\Proj\\"), "/d:/Work/Proj");
  assert.equal(normalizeAllowedDir("/D:"), "/d:/");
  assert.equal(normalizeAllowedDir("/D:/"), "/d:/");
  assert.equal(normalizeAllowedDir("/tmp/a/../b"), null);
  assert.equal(normalizeAllowedDir("relative/path"), null);

  // Null whitelist means the host does not report allowed roots -> fall back to server check.
  assert.equal(isAllowedCommentFolder("/anywhere/sub", null), true);
  assert.equal(isAllowedCommentFolder("/D:/work/proj", []), false);

  // Exact match, nested match, and Windows drive-letter case insensitivity.
  assert.equal(isAllowedCommentFolder("/d:/work/proj", ["/D:/work/proj"]), true);
  assert.equal(isAllowedCommentFolder("/D:/work/proj/sub/", ["/d:/work/proj"]), true);
  assert.equal(isAllowedCommentFolder("/D:", ["/d:/"]), true);

  // Segment boundary: /proj must not authorize /proj2.
  assert.equal(isAllowedCommentFolder("/D:/work/proj2", ["/D:/work/proj"]), false);

  // Hidden segments below root are rejected, while hidden ancestors inside the authorized root itself stay allowed.
  assert.equal(isAllowedCommentFolder("/D:/work/proj/.hidden", ["/D:/work/proj"]), false);
  assert.equal(isAllowedCommentFolder("/D:/work/proj/.git/sub", ["/D:/work/proj"]), false);
  assert.equal(isAllowedCommentFolder("/D:/repo/.claude/wt/sim", ["/D:/repo/.claude/wt"]), true);
  assert.equal(isAllowedCommentFolder("/D:/repo/.claude/wt/.secret", ["/D:/repo/.claude/wt"]), false);
});

test("Format 3 without baseDir triggers zero HTTP 403 comment probes or folder watches, and clears prior watch once", async () => {
  const { machine, calls } = makeHarness({
    session: { initial: [], home: "/D:/work", allowed: [] },
    apiHandler(route, request) {
      if (route === "api/library") {
        if (request.body.path.endsWith(".rnl.json")) {
          return { library: { text: '{"format":3}', packages: {} }, allowed: [] };
        }
        return { library: null, allowed: [] };
      }
      if (route === "api/open") {
        return { path: request.body.path, allowed: ["/D:/work/allowed"] };
      }
      if (route.startsWith("api/comment-names")) {
        return { names: ["a.sp.comment.rnl"], caseless: true };
      }
      if (route === "api/watch-folders") {
        return { ok: true };
      }
      throw new Error(`Unexpected route: ${route}`);
    },
  });

  const shell = await machineShell(machine);
  await shell.libraryManifest("/D:/work/f3/top.rnl.json");

  // Populate machineFiles by reading the Format 3 entry (as opening a Format 3 entry does).
  const f3Entry = "/D:/work/f3/top.sp";
  const openedF3 = shell.sourceForPath(null, f3Entry);
  await openedF3.open(false);

  // Startup Format 3 without baseDir: 0 comment-names and 0 watch-folders requests.
  assert.deepEqual(await shell.commentNames(openedF3, f3Entry), { names: [], caseless: false });
  await shell.watchCommentFolder(f3Entry);
  assert.equal(calls.filter((c) => c.route.startsWith("api/comment-names")).length, 0);
  assert.equal(calls.filter((c) => c.route === "api/watch-folders").length, 0);

  // Open an ordinary allowed file -> api/open refreshes allowedDirs -> probes & watches normally.
  machine.choose = async () => ({ path: "/D:/work/allowed/a.sp" });
  const picked = await shell.pick("file");
  await picked.open(false);
  assert.deepEqual(await shell.commentNames(picked, picked.path), { names: ["a.sp.comment.rnl"], caseless: true });
  await shell.watchCommentFolder(picked.path);
  assert.deepEqual(
    calls.filter((c) => c.route === "api/watch-folders").map((c) => c.request.body.folder),
    ["/D:/work/allowed/"],
  );

  // Switch back to an unallowed Format 3 without baseDir -> clears prior watch ONCE with folder: null, then stays silent.
  await shell.libraryManifest("/D:/work/f3/top.rnl.json");
  assert.deepEqual(await shell.commentNames(openedF3, f3Entry), { names: [], caseless: false });
  await shell.watchCommentFolder(f3Entry);
  await shell.watchCommentFolder("/D:/work/f3/other.sp");
  assert.deepEqual(
    calls.filter((c) => c.route === "api/watch-folders").map((c) => c.request.body.folder),
    ["/D:/work/allowed/", null],
  );
  assert.equal(calls.filter((c) => c.route.startsWith("api/comment-names")).length, 1);
});

test("Format 3 with baseDir refreshes allowedDirs and probes/watches that directory normally", async () => {
  const { machine, calls } = makeHarness({
    session: { initial: [], home: "/D:/work", allowed: [] },
    apiHandler(route) {
      if (route === "api/library") {
        return { library: { text: '{"format":3}', packages: {} }, allowed: ["/D:/work/f3-base"] };
      }
      if (route.startsWith("api/comment-names")) {
        return { names: ["top.sp.comment.rnl"], caseless: true };
      }
      if (route === "api/watch-folders") {
        return { ok: true };
      }
      throw new Error(`Unexpected route: ${route}`);
    },
  });

  const shell = await machineShell(machine);
  const lib = await shell.libraryManifest("/D:/work/f3-base/rnl.json");
  const entry = lib.sourceFor("/D:/work/f3-base/sub/top.sp");
  await entry.open(false);

  const names = await shell.commentNames(entry, entry.path);
  assert.deepEqual(names, { names: ["top.sp.comment.rnl"], caseless: true });
  await shell.watchCommentFolder(entry.path);
  assert.deepEqual(
    calls.filter((c) => c.route === "api/watch-folders").map((c) => c.request.body.folder),
    ["/D:/work/f3-base/sub/"],
  );
  assert.equal(calls.filter((c) => c.route.startsWith("api/comment-names")).length, 1);
});

test("api/path, api/folder, api/allow, and api/project-folder all refresh allowedDirs", async () => {
  const { machine, calls } = makeHarness({
    session: { initial: [], home: "/work", allowed: [] },
    apiHandler(route) {
      if (route.startsWith("api/path?")) {
        return { files: [], dirs: ["/work/pdk"], truncated: false, allowed: ["/work/pdk"] };
      }
      if (route === "api/project-folder") {
        return { dir: "/work/proj", project: "p1", allowed: ["/work/pdk", "/work/proj"] };
      }
      if (route === "api/project-existing") {
        return { existing: [] };
      }
      if (route === "api/allow") {
        return { ok: true, allowed: ["/work/pdk", "/work/proj", "/work/copy"] };
      }
      if (route === "api/save-as") {
        return { path: "/work/copy/a.sp.comment.rnl" };
      }
      if (route === "api/open") {
        return { path: "/work/copy/a.sp.comment.rnl", allowed: ["/work/pdk", "/work/proj", "/work/copy"] };
      }
      if (route.startsWith("api/comment-names")) {
        return { names: ["x.comment.rnl"], caseless: false };
      }
      throw new Error(`Unexpected route: ${route}`);
    },
  });

  const shell = await machineShell(machine);
  assert.deepEqual(await shell.commentNames(null, "/work/pdk/cell.sp"), { names: [], caseless: false });

  await shell.pathPackages("/work/pdk", false);
  assert.deepEqual(await shell.commentNames(null, "/work/pdk/cell.sp"), { names: ["x.comment.rnl"], caseless: false });
  assert.deepEqual(await shell.commentNames(null, "/work/proj/top.sp"), { names: [], caseless: false });

  machine.choose = async () => ({ path: "/work/proj" });
  await shell.projectRoot({ path: "/work/archive.zip" }, { files: [] });
  assert.deepEqual(await shell.commentNames(null, "/work/proj/top.sp"), { names: ["x.comment.rnl"], caseless: false });

  machine.choose = async () => ({ path: "/work/copy/a.sp.comment.rnl" });
  await shell.saveAs(null, { name: "a.sp.comment.rnl", text: "* note\n" }, "utf8", { newOnly: true });
  assert.deepEqual(await shell.commentNames(null, "/work/copy/a.sp"), { names: ["x.comment.rnl"], caseless: false });

  assert.equal(calls.filter((c) => c.route.startsWith("api/comment-names")).length, 3);
});

test("VS Code or legacy servers omitting allowed fall back cleanly, and watch rejection stops the retry storm", async () => {
  const { machine, calls } = makeHarness({
    // No `allowed` field on session (VS Code host)
    session: { initial: [], home: "/work" },
    apiHandler(route) {
      if (route.startsWith("api/comment-names")) {
        return { names: ["top.sp.comment.rnl"], caseless: false };
      }
      if (route === "api/watch-folders") {
        return Promise.reject(new Error("403 forbidden"));
      }
      if (route.startsWith("api/changes")) {
        return { version: 1, changed: [], watchingCommentFolder: false };
      }
      throw new Error(`Unexpected route: ${route}`);
    },
  });

  const shell = await machineShell(machine);
  const src = shell.sourceForPath(null, "/work/top.sp");
  await src.open(false);

  // Without `allowed`, commentNames falls back to querying the host.
  const names = await shell.commentNames(src, src.path);
  assert.deepEqual(names, { names: ["top.sp.comment.rnl"], caseless: false });

  // First watch attempt fails with 403; subsequent polls and same-folder re-registrations must not retry.
  await assert.rejects(() => shell.watchCommentFolder(src.path), /403 forbidden/);
  await shell.fileChanges(0);
  await shell.fileChanges(1);
  await shell.watchCommentFolder(src.path);
  assert.equal(calls.filter((c) => c.route === "api/watch-folders").length, 1);
});

test("older servers that return allowed on session but omit it on mutating routes drop back to fallback mode", async () => {
  const { machine, calls } = makeHarness({
    session: { initial: [], home: "/work", allowed: [] },
    apiHandler(route) {
      if (route === "api/folder") {
        // Legacy server response without `allowed`
        return { files: ["/work/added/top.sp"], truncated: [], limit: 2000 };
      }
      if (route.startsWith("api/comment-names")) {
        return { names: ["top.sp.comment.rnl"], caseless: false };
      }
      if (route === "api/watch-folders") {
        return { ok: true };
      }
      throw new Error(`Unexpected route: ${route}`);
    },
  });
  machine.choose = async () => ({ path: "/work/added" });

  const shell = await machineShell(machine);
  const items = await shell.include("folder");
  assert.equal(items.length, 1);
  await items[0].source.open(false);

  // Because api/folder omitted `allowed`, allowedDirs dropped to null instead of staying stale `[]`.
  const names = await shell.commentNames(items[0].source, "/work/added/top.sp");
  assert.deepEqual(names, { names: ["top.sp.comment.rnl"], caseless: false });
  await shell.watchCommentFolder("/work/added/top.sp");
  assert.equal(calls.filter((c) => c.route === "api/watch-folders").length, 1);
});
