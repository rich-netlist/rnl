// Solve > Use Outdated Layouts (apps/viewer-ui/outdated-layouts.js): a record of the solver made for a circuit that has
// changed since takes no effect, with the hint generated-circuit-changed (17), unless the user turns this on. It is off
// at start, held for the window alone, and reads the netlist shown again; every shell reads with it, as the core's
// `ignore_circuit`. The problems list offers it under the first such hint.
import { expect, test } from "../viewer.js";

/** A netlist whose record of the solver places R1, written for another circuit than the one it has now. */
const OUTDATED = "* outdated\nR1 a b 1k\nR2 b 0 1k\n"
  + "* @RNL(type=\"generated\", priority=\"high\", circuit=\"0000000000000000\") {\n*   #R1 @PLACE(4, 0)\n* }\n.end\n";
const ID = "toggle-outdated-layouts";

for (const platform of ["desktop", "web"]) {
  test(`${platform}: Use Outdated Layouts is off at start, reads the netlist again with its changes kept, and is not saved`, async ({ page, viewer }) => {
    await viewer.open("04-hierarchy", { platform, settings: "1" });
    expect(await page.evaluate((id) => window.viewer.checked(id), ID)).toBe(false);
    // the shell is told so at start: a native menu's check item starts checked
    expect(await viewer.calls("setCheck")).toEqual(expect.arrayContaining([[ID, false]]));
    await page.evaluate(() => window.viewer.command("toggle-edit"));
    const text = await page.locator("#source textarea:visible").inputValue();
    await page.locator("#source textarea:visible").fill(text + "\n* pending text\n");
    const pending = await page.evaluate(() => window.viewer.edits);
    await viewer.build(() => page.evaluate((id) => window.viewer.command(id), ID));
    expect(await page.evaluate((id) => window.viewer.checked(id), ID)).toBe(true);
    expect(await page.evaluate(async () => (await import("./state.js")).outdatedLayouts)).toBe(true);
    expect(await page.evaluate(() => window.viewer.edits)).toEqual(pending);
    await expect(page.locator("#source textarea:visible")).toHaveValue(text + "\n* pending text\n");
    await viewer.build(() => page.evaluate((id) => window.viewer.command(id), ID));
    expect(await page.evaluate((id) => window.viewer.checked(id), ID)).toBe(false);
    // held for the window alone: nothing of it among the settings
    const settings = await page.evaluate(() => JSON.parse(sessionStorage.getItem("fake-settings") || "{}"));
    expect(Object.keys(settings).filter((k) => /outdated|circuit/i.test(k))).toEqual([]);
  });

  test(`${platform}: under the first hint of a layout solved for an earlier circuit, a button turns Use Outdated Layouts on`, async ({ page, viewer }) => {
    await viewer.open("04-hierarchy", { platform });
    // the problems of a document with two such records, as the core gives them
    await page.evaluate(async () => {
      const hint = (line) => ({ severity: "hint", code: "RNL2606", name: "generated-circuit-changed", file: "04-hierarchy.sp",
        file_index: 0, line, col: 1, message: "the circuit of the level has changed since it was solved: solve it again; this record of the solver takes no effect (17)" });
      (await import("./problems.js")).renderDiagnostics([hint(3), hint(9)]);
    });
    const offer = page.locator("#diags > li.outdated-hint");
    await expect(offer).toHaveCount(1);
    await expect(offer).toContainText("Solve › Use Outdated Layouts");
    // (the reading again gives the fixture's own problems, with none of these)
    await viewer.build(() => offer.getByRole("button", { name: "Use Outdated Layouts" }).click());
    expect(await page.evaluate((id) => window.viewer.checked(id), ID)).toBe(true);
    await expect(page.locator("#diags > li.outdated-hint")).toHaveCount(0);
  });
}

test("the desktop shell reads, and draws images, with Use Outdated Layouts only when it is on, and keeps those readings apart", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  const sent = await page.evaluate(async () => {
    const invoked = [];
    window.__TAURI__ = {
      event: { listen: async () => () => {} },
      core: { invoke: async (command, args) => { invoked.push([command, args]); return command === "solve_preview" ? {} : null; } },
      webview: { getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }) },
    };
    const desktop = (await import("../shells/desktop.js")).default;
    const { setOutdatedLayouts } = await import("./state.js");
    const source = { name: "/w/top.sp", path: "/w/top.sp" };
    const sentWith = async (on) => {
      setOutdatedLayouts(on);
      invoked.length = 0;
      const reader = await desktop.reader(source, null, {});
      await reader.outline();
      await reader.readFile("top.sp", false);
      await desktop.solve(source, {}, null);
      await desktop.exportSvg({ level: 0, title: "top.sp", overlays: {}, source, edits: null, preview: false });
      const given = invoked.filter(([command]) => ["read_outline", "read_file", "solve_preview", "export_svg"].includes(command))
        .map(([command, args]) => [command, (args.source ?? args).ignoreCircuit ?? null]);
      return { given, options: reader.options.ignoreCircuit ?? null };
    };
    const result = { on: await sentWith(true), off: await sentWith(false) };
    setOutdatedLayouts(false);
    return result;
  });
  // a solve reads as the language does: what it writes is made for the circuit as it is now
  expect(sent.on.given).toEqual([["read_outline", true], ["read_file", true], ["solve_preview", null], ["export_svg", true]]);
  expect(sent.on.options).toBe(true);
  expect(sent.off.given).toEqual([["read_outline", null], ["read_file", null], ["solve_preview", null], ["export_svg", null]]);
  expect(sent.off.options).toBeNull();
});

test.describe("with the real core of the web viewer", () => {
  test.skip(!process.env.RNL_WEB_URL, "the web site is not built: RNL_WEB=0");

  test("a layout solved for an earlier circuit takes no effect, with the hint; Use Outdated Layouts shows it, and off again hides it", async ({ page }) => {
    await page.route("https://rich-netlist.github.io/rnl-packages/**", (route) => route.abort());
    await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
    await expect(page.locator("#menubar")).toBeVisible();
    // The standard package adds one ground and three net labels independently of R1's layout.
    const usages = ["$GROUND_SYMBOL", "$NET_LABEL_SYMBOL", "$NET_LABEL_SYMBOL", "$NET_LABEL_SYMBOL"];
    const read = async (action) => {
      await page.evaluate(() => { window.seen = new WeakSet(window.viewer.doc ? [window.viewer.doc] : []); });
      await action();
      await page.waitForFunction(() => window.viewer.doc && !window.seen.has(window.viewer.doc) && !document.body.classList.contains("busy"));
      return page.evaluate(() => ({
        unplaced: window.viewer.doc.levels[0].unplaced.filter(u => u.kind === "instance").map(u => u.name.toLowerCase()),
        usages: window.viewer.doc.levels[0].unplaced.filter(u => u.kind === "usage").map(u => u.symbol).sort(),
        outdated: window.viewer.doc.diagnostics.filter((d) => d.name === "generated-circuit-changed").length,
      }));
    };
    const opened = await read(() => page.locator("#file-input").setInputFiles({ name: "outdated.sp", mimeType: "text/plain", buffer: Buffer.from(OUTDATED) }));
    expect(opened).toEqual({ unplaced: ["r1", "r2"], usages, outdated: 1 });
    await expect(page.locator("#diags > li.diag.hint .code", { hasText: "RNL2606" })).toHaveCount(1);
    const used = await read(() => page.locator("#diags > li.outdated-hint").getByRole("button", { name: "Use Outdated Layouts" }).click());
    expect(used).toEqual({ unplaced: ["r2"], usages, outdated: 0 });
    expect(await page.evaluate((id) => window.viewer.checked(id), ID)).toBe(true);
    await expect(page.locator("#diags > li.outdated-hint")).toHaveCount(0);
    // off again, from the Solve menu
    await page.getByRole("menuitem", { name: "Solve", exact: true }).click();
    const again = await read(() => page.locator(`[data-id="${ID}"]`).click());
    expect(again).toEqual({ unplaced: ["r1", "r2"], usages, outdated: 1 });
    expect(await page.evaluate((id) => window.viewer.checked(id), ID)).toBe(false);
  });
});
