// A library read in place on the desktop (apps/viewer-ui/library-open.js, units.js; apps/desktop/src/units.rs): a
// manifest among the files opened, told by its content, opens its library; File > Open Library Folder takes the
// manifest from the folder's own JSON files; and the desktop shell gives a unit's bindings, leaves and library folders
// to every reading, solve and image of it, and nothing to a netlist of no library.
import { expect, test } from "../viewer.js";

const MANIFEST = {
  format: 2, entries: ["tb"], leaves: ["nch"], packageDirs: ["pkg"], searchPaths: ["../models"],
  units: {
    tb: { dir: "benches/tb", entry: "tb.sp", uses: { dut: "cmp" } },
    cmp: { dir: "units/cmp", entry: "cmp.sp", definitions: ["comp"], symbol: "sym/cmp.rnl" },
  },
};
/** What a build of the unit tb takes besides its files, its paths joined to the manifest's folder /w/lib. */
const TB = {
  bindings: [{ name: "dut", entry: "/w/lib/units/cmp/cmp.sp", definition: "comp", symbol: "/w/lib/sym/cmp.rnl" }],
  leaves: ["nch"], packageDirs: ["/w/lib/pkg"], searchPaths: ["/w/models"],
};

/**
 * Open the page with the fake desktop shell, given what the desktop shell gives a library (desktop.js, units.rs):
 * `libraryManifest`, the text of each file of `window.library.manifests` by path, and `pickLibrary`, the folder
 * `window.library.folder`, once; the files of a library are built from the fixture 04-hierarchy.
 */
async function openDesktop(page, viewer) {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  await page.evaluate(async () => {
    const library = (window.library = { manifests: {}, folder: null, asked: [] });
    const sourceFor = (path) => ({ name: path, path, fixture: "04-hierarchy" });
    const { shell } = await import("./shell.js");
    shell.libraryManifest = async (path) => {
      library.asked.push(path);
      const text = library.manifests[path];
      return text === undefined ? null : { text, sourceFor };
    };
    shell.pickLibrary = async () => {
      const folder = library.folder;
      library.folder = null;
      return folder && { ...folder, sourceFor };
    };
  });
}

/** The source shown: its path, and the unit it is of, by id. */
const shown = (page) => page.evaluate(async () => {
  const source = (await import("./open.js")).currentSource();
  return { path: source?.path, unit: (await import("./units.js")).unitOf(source)?.id ?? null };
});

test("a file opened that is a library's manifest opens the library on its entry; any other file opens as itself", async ({ page, viewer }) => {
  await openDesktop(page, viewer);
  await page.evaluate((text) => {
    window.library.manifests["/w/lib/library.json"] = text;
    window.fakeShell.picks = [{ name: "/w/lib/library.json", path: "/w/lib/library.json" }];
  }, JSON.stringify(MANIFEST));
  await viewer.build(() => page.evaluate(() => window.viewer.command("open")));
  expect(await shown(page)).toEqual({ path: "/w/lib/benches/tb/tb.sp", unit: "tb" });
  // the unit's builds take its bindings by the entries of the units it uses, its leaves and the library's folders
  const request = await page.evaluate(async () => {
    const { unitOf } = await import("./units.js");
    const unit = unitOf((await import("./open.js")).currentSource());
    return unit.library.request(unit.id);
  });
  expect(request).toEqual({ bindings: TB.bindings, leaves: TB.leaves, package_dirs: TB.packageDirs, search_paths: TB.searchPaths });

  // a netlist opened is asked about, and opens as itself
  await page.evaluate(() => { window.fakeShell.picks = [{ name: "/w/top.sp", path: "/w/top.sp", fixture: "04-hierarchy" }]; });
  await viewer.build(() => page.evaluate(() => window.viewer.command("open")));
  expect(await shown(page)).toEqual({ path: "/w/top.sp", unit: null });
  expect(await page.evaluate(() => window.library.asked)).toEqual(["/w/lib/library.json", "/w/top.sp"]);

  // a manifest that is wrong says why, and the document shown stays
  await page.evaluate(() => {
    window.library.manifests["/w/bad.json"] = JSON.stringify({ format: 2, entries: ["x"], units: {} });
    window.fakeShell.picks = [{ name: "/w/bad.json", path: "/w/bad.json" }];
    window.viewer.command("open");
  });
  await expect(page.getByRole("dialog")).toContainText("Could not open the library");
  expect(await shown(page)).toEqual({ path: "/w/top.sp", unit: null });
});

test("File > Open Library Folder takes the manifest from the folder's own JSON files, not those of a folder in it", async ({ page, viewer }) => {
  await openDesktop(page, viewer);
  const choose = (manifests) => page.evaluate(({ text, manifests }) => {
    window.library.folder = {
      root: "/w/lib",
      manifests: manifests.map((path) => ({ path, name: path.slice("/w/lib/".length), size: text.length, read: async () => text })),
    };
    window.viewer.command("open-library");
  }, { text: JSON.stringify(MANIFEST), manifests });
  await choose(["/w/lib/units/cmp/inner.json"]);
  await expect(page.getByRole("dialog")).toContainText("The folder has no library manifest");
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await viewer.build(() => choose(["/w/lib/library.json", "/w/lib/units/cmp/inner.json"]));
  expect(await shown(page)).toEqual({ path: "/w/lib/benches/tb/tb.sp", unit: "tb" });
});

test("File > Open Library Folder says which JSON file is too large to be a manifest, and does not read it", async ({ page, viewer }) => {
  await openDesktop(page, viewer);
  const choose = (manifests) => page.evaluate(({ text, manifests }) => {
    window.library.read = [];
    window.library.folder = {
      root: "/w/lib",
      manifests: manifests.map(([path, size]) => ({ path, name: path.slice("/w/lib/".length), size,
        read: async () => { window.library.read.push(path); return text; } })),
    };
    window.viewer.command("open-library");
  }, { text: JSON.stringify(MANIFEST), manifests });
  const large = 256 * 1024 * 1024 + 1;
  // alone: there is no manifest, and the file too large is named
  await choose([["/w/lib/huge.json", large]]);
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("The folder has no library manifest");
  await expect(dialog).toContainText("huge.json: larger than 256 MB");
  expect(await page.evaluate(() => window.library.read)).toEqual([]);
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  // beside a manifest: the user is asked, told why the other is not offered, and opens the one found
  await choose([["/w/lib/library.json", 100], ["/w/lib/huge.json", large]]);
  await expect(dialog).toContainText("The folder has 1 library manifest.");
  await expect(dialog).toContainText("huge.json: larger than 256 MB");
  expect(await page.evaluate(() => window.library.read)).toEqual(["/w/lib/library.json"]);
  await expect(dialog.getByRole("option", { name: "library.json" })).toHaveAttribute("aria-selected", "true");
  await viewer.build(() => dialog.getByRole("button", { name: "Open" }).click());
  expect(await shown(page)).toEqual({ path: "/w/lib/benches/tb/tb.sp", unit: "tb" });
});

test("the desktop shell gives a unit's bindings, leaves and folders to its readings, solves and images, and none to another netlist", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  const sent = await page.evaluate(async (manifest) => {
    const invoked = [];
    window.__TAURI__ = {
      event: { listen: async () => () => {} },
      core: { invoke: async (command, args) => { invoked.push([command, args]); return command === "solve_preview" ? {} : null; } },
      webview: { getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }) },
    };
    const desktop = (await import("../shells/desktop.js")).default;
    const { libraryOf, unitSource } = await import("./units.js");
    const unit = unitSource(libraryOf(manifest, "/w/lib", (path) => ({ name: path, path })), "tb");
    const plain = { name: "/w/top.sp", path: "/w/top.sp" };
    const unitsSent = async (source) => {
      invoked.length = 0;
      const reader = await desktop.reader(source, null, {});
      await reader.outline();
      await reader.readFile("tb.sp", false);
      await desktop.solve(source, {}, null);
      await desktop.exportSvg({ level: 0, title: "tb", overlays: {}, source, edits: null, preview: false });
      const units = invoked.filter(([command]) => ["read_outline", "read_file", "solve_preview", "export_svg"].includes(command))
        .map(([command, args]) => [command, args.source ? args.source.unit : args.unit]);
      return { units, options: reader.options.unit ?? null };
    };
    return { unit: await unitsSent(unit), plain: await unitsSent(plain) };
  }, MANIFEST);
  expect(sent.unit.units).toEqual([["read_outline", TB], ["read_file", TB], ["solve_preview", TB], ["export_svg", TB]]);
  // the page's readings of a unit are kept apart from those of the same file opened alone (file-reading.js)
  expect(sent.unit.options).toEqual(TB);
  expect(sent.plain.units).toEqual([["read_outline", null], ["read_file", null], ["solve_preview", null], ["export_svg", null]]);
  expect(sent.plain.options).toBeNull();
});
