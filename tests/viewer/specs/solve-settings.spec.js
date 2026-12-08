// Solve > Settings (apps/viewer-ui/solve-settings.js): a dialog for the settings of the solver, drawn from the
// table the shell gives (docs/solver-settings-table.md), so that the page keeps no key, bound or default of its
// own. The page keeps only what differs from the table's defaults, and a solve gets that written as RNL named
// parameters, as `rnl solve --solver-config` takes them, which the shell can ask the solver to check. The fake
// shell's table is the solver's at the time of writing; the page is tested against its shape.

import { readFileSync } from "node:fs";
import { dialogGone, expect, test } from "../viewer.js";

const DESKTOP = { platform: "desktop" };
const T4 = "T4-miller-conflicts";

// The objectives as the fake shell's copy of the solver's table has them: the default layers in order,
// then the others in the table's order, which the dialog shows off after them.
const SHELL = readFileSync(new URL("../fake-shell.js", import.meta.url), "utf8");
const listed = (key) => {
  const from = SHELL.indexOf(`\n  ${key}: [`);
  return [...SHELL.slice(from, SHELL.indexOf("\n  ],", from)).matchAll(/"name":"(\w+)"/g)].map((m) => m[1]);
};
const DEFAULT_ORDER = listed("default_objectives");
const OFF = listed("objectives").filter((n) => !DEFAULT_ORDER.includes(n));

/** The dialog shown. */
const dialog = (page) => page.locator("dialog.dialog");

/** The setting of a key in the dialog. */
const setting = (page, key) => dialog(page).locator(`.setting[data-key="${key}"]`);

/** The control of a setting, by its key. */
const field = (page, key) => dialog(page).getByLabel(key, { exact: true });

/** An objective's row of the dialog, of the setting `objectives`, or of the setting `key`. */
const objective = (page, name, key = "objectives") => setting(page, key).locator(`.objective[data-name="${name}"]`);

/** The rows of the setting `lines_order` in the order shown: the name, and whether it is fixed or else on. */
const ranks = (page) =>
  setting(page, "lines_order")
    .locator(".objective")
    .evaluateAll((rows) => rows.map((r) => [r.dataset.name, r.classList.contains("fixed") ? "fixed" : !r.classList.contains("off")]));

/** Open Solve > Settings. */
async function open(page) {
  await page.evaluate(() => window.viewer.command("solve-settings"));
  await expect(dialog(page).locator(".dialog-title")).toHaveText("Solver Settings");
}

/** Press OK, and wait until the dialog is gone. */
async function ok(page) {
  await dialog(page).getByRole("button", { name: "OK" }).click();
  await expect(dialog(page)).toHaveCount(0);
}

/** The objectives of the dialog in the order shown, each with whether it is on. */
const order = (page) =>
  setting(page, "objectives")
    .locator(".objective")
    .evaluateAll((rows) => rows.map((r) => [r.dataset.name, !r.classList.contains("off")]));

/** The text of the settings the dialog says the solver gets. */
const asText = (page) => dialog(page).locator(".settings-text");

/** Run a solve and wait until it is shown as a preview; the settings the shell was last given. */
async function solved(page, viewer) {
  const before = (await viewer.calls("solve")).length;
  await page.evaluate(() => window.viewer.command("solve"));
  await expect.poll(async () => (await viewer.calls("solve")).length).toBe(before + 1);
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"));
  // the settings, not which circuit (solve.spec.js)
  const { level, ...settings } = (await viewer.calls("solve")).at(-1)[1];
  return settings;
}

test("the web has no Solve settings, and its command does nothing", async ({ page, viewer }) => {
  await viewer.open(T4);
  await page.evaluate(() => window.viewer.command("solve-settings"));
  await expect(dialog(page)).toHaveCount(0);
  expect(await viewer.calls("solverTable")).toEqual([]);
});

test.describe("on the desktop", () => {
  test.beforeEach(async ({ viewer }) => {
    await viewer.open(T4, DESKTOP);
  });

  test("Settings is in the Solve menu, where Time Limit was", async ({ page }) => {
    const solve = await page.evaluate(async () => {
      const table = await (await fetch("commands.json")).json();
      return table.menus.find((m) => m.label === "&Solve").items.filter((i) => i !== "-").map((i) => [i.id, i.label]);
    });
    expect(solve.map(([id]) => id)).toEqual([
      "solve", "solve-all", "solve-respace", "solve-respace-all", "solve-close", "solve-save", "solve-save-utf8",
      "toggle-layout", "toggle-skeleton-symbols", "toggle-skeleton-wires",
      "toggle-outdated-layouts",
      "solve-settings",
    ]);
    expect(solve.at(-1)).toEqual(["solve-settings", "S&ettings..."]);
  });

  test("the dialog is drawn from the solver's table: its groups, its defaults, what it says of each, and what these settings are not", async ({ page, viewer }) => {
    await open(page);
    expect(await viewer.calls("solverTable")).toEqual([[]]);
    // the groups, in the table's order, with its titles
    await expect(dialog(page).locator("fieldset > legend")).toHaveText([
      "Layout", "Search and preferences", "Limit of each level's solve", "Caps on the search and the router", "Report", "Time for the whole file",
    ]);
    // the defaults of the table
    await expect(field(page, "spacing_x")).toHaveValue("0");
    await expect(field(page, "spacing_y")).toHaveValue("0");
    await expect(field(page, "grid")).toHaveValue("1");
    await expect(field(page, "tolerance")).toHaveValue("0.000001");
    await expect(field(page, "limit")).toHaveValue("time");
    await expect(field(page, "seconds")).toHaveValue("10");
    await expect(field(page, "astar_expansions")).toHaveValue("200000");
    await expect(field(page, "report_hints")).not.toBeChecked();
    // what the solver says of a setting and of a choice
    await expect(setting(page, "astar_expansions").locator(".settings-hint")).toContainText("The most cells the router expands for one net.");
    await expect(setting(page, "limit").locator(".choice-what")).toHaveText("Each level stops after the given seconds.");
    // there is one layout: no setting chooses it, and none is hidden for another
    await expect(setting(page, "layout")).toHaveCount(0);
    await expect(dialog(page).locator(".settings-other")).toHaveCount(0);
    // a setting with no default is given or not: junction is not, and its box waits until it is
    await expect(setting(page, "junction").getByLabel("set")).not.toBeChecked();
    await expect(field(page, "junction")).toBeDisabled();
    // the priority of a constraint is written in the netlist
    await expect(dialog(page).locator(".settings-note")).toContainText("priority of a constraint, low, normal or high, is written in the netlist");
    await expect(dialog(page).locator(".settings-note")).toContainText("not set here");
    // the objectives: the default layers in order, then those that are off, each shown
    expect(await order(page)).toEqual([...DEFAULT_ORDER.map((n) => [n, true]), ...OFF.map((n) => [n, false])]);
    await expect(setting(page, "objectives").locator(".objective:not([hidden])")).toHaveCount(DEFAULT_ORDER.length + OFF.length);
    await expect(objective(page, "crowding").locator(".objective-level")).toHaveText("1");
    await expect(objective(page, "overlaps").locator(".objective-level")).toHaveText("off");
    await expect(objective(page, "overlaps").locator(".objective-what")).toHaveText("No symbols overlapping.");
    await expect(asText(page)).toHaveText("Equivalent CLI command: rnl solve --solver-config 'reroute_nets=true'");
    // Cancel keeps nothing, and a solve gets the defaults
    await dialog(page).getByRole("button", { name: "Cancel" }).click();
    await dialogGone(page);
    expect(await viewer.stored("solve-config")).toBeNull();
    expect(await solved(page, viewer)).toEqual({ config: "reroute_nets=true", timeall: null });
  });

  test("a setting's conditions: the work and the seconds follow the limit", async ({ page }) => {
    await open(page);
    // a time limit has seconds; the work is shown only for a limit of work, where it is required
    await expect(setting(page, "seconds")).toBeVisible();
    await expect(setting(page, "work")).toBeHidden();
    await expect(setting(page, "safety_seconds")).toBeHidden();
    await field(page, "limit").selectOption("work");
    await expect(setting(page, "seconds")).toBeHidden();
    await expect(setting(page, "work")).toBeVisible();
    await expect(setting(page, "work").getByLabel("set")).toBeChecked();
    await expect(setting(page, "work").getByLabel("set")).toBeDisabled();
    await expect(setting(page, "safety_seconds")).toBeVisible();
  });

  test("the settings reach the solve as named parameters, and the solver is asked whether it takes them", async ({ page, viewer }) => {
    await open(page);
    await field(page, "spacing_x").fill("3");
    await field(page, "astar_expansions").fill("8000");
    await expect(asText(page)).toHaveText("Equivalent CLI command: rnl solve --solver-config 'astar_expansions=8000,reroute_nets=true,spacing_x=3'");
    await ok(page);
    expect(await viewer.stored("solve-config")).toEqual({ astar_expansions: 8000, spacing_x: 3 });
    expect((await viewer.calls("checkSettings")).at(-1)).toEqual(["astar_expansions=8000,reroute_nets=true,spacing_x=3"]);
    expect(await solved(page, viewer)).toEqual({ config: "astar_expansions=8000,reroute_nets=true,spacing_x=3", timeall: null });
    // what was kept shows again
    await open(page);
    await expect(field(page, "astar_expansions")).toHaveValue("8000");
    await expect(field(page, "spacing_x")).toHaveValue("3");
    // Restore Defaults sets the fields, and OK keeps no change at all
    await dialog(page).getByRole("button", { name: "Restore Defaults" }).click();
    await expect(field(page, "astar_expansions")).toHaveValue("200000");
    await expect(field(page, "spacing_x")).toHaveValue("0");
    await ok(page);
    expect(await viewer.stored("solve-config")).toEqual({});
    expect(await solved(page, viewer)).toEqual({ config: "reroute_nets=true", timeall: null });
  });

  test("a limit of work, no rounding to a grid, and a junction given or not: each as the table types it", async ({ page, viewer }) => {
    await open(page);
    await field(page, "limit").selectOption("work");
    await field(page, "work").fill("5000");
    // `grid` is a number or false: the box beside it says what false means
    await field(page, "Positions are not rounded to a grid.").check();
    await expect(field(page, "grid")).toBeDisabled();
    // a string that is given: the junction, whose empty text draws none
    await setting(page, "junction").getByLabel("set").check();
    await expect(field(page, "junction")).toBeEnabled();
    await field(page, "junction").fill("$JUNCTION");
    await expect(asText(page)).toHaveText(`Equivalent CLI command: rnl solve --solver-config 'grid=false,junction="$JUNCTION",limit="work",reroute_nets=true,work=5000'`);
    await ok(page);
    expect(await solved(page, viewer)).toEqual({ config: 'grid=false,junction="$JUNCTION",limit="work",reroute_nets=true,work=5000', timeall: null });
    // a number for the grid again, and the junction not given
    await open(page);
    await expect(field(page, "Positions are not rounded to a grid.")).toBeChecked();
    await field(page, "Positions are not rounded to a grid.").uncheck();
    await field(page, "grid").fill("0.5");
    await setting(page, "junction").getByLabel("set").uncheck();
    await ok(page);
    expect(await viewer.stored("solve-config")).toEqual({ grid: 0.5, limit: "work", work: 5000 });
  });

  test("the group-tree start's work is a number, false, or left out; it follows a limit of time or work", async ({ page, viewer }) => {
    await open(page);
    const row = setting(page, "tree_work");
    const set = row.getByLabel("set");
    const unlimited = row.getByLabel("The group-tree start refines until its search ends or the budget runs out.");
    // lines with the time limit: the row is there, left out (no default), and nothing of it is given
    await expect(row).toBeVisible();
    await expect(set).not.toBeChecked();
    await expect(field(page, "tree_work")).toBeDisabled();
    await expect(asText(page)).toHaveText("Equivalent CLI command: rnl solve --solver-config 'reroute_nets=true'");
    // a number: given with the others, in the order of their names
    await set.check();
    await expect(field(page, "tree_work")).toBeEnabled();
    await field(page, "tree_work").fill("81000");
    await expect(asText(page)).toHaveText(`Equivalent CLI command: rnl solve --solver-config 'reroute_nets=true,tree_work=81000'`);
    await field(page, "limit").selectOption("work");
    await field(page, "work").fill("243750");
    await expect(row).toBeVisible();
    await expect(asText(page)).toHaveText(`Equivalent CLI command: rnl solve --solver-config 'limit="work",reroute_nets=true,tree_work=81000,work=243750'`);
    // false says what it means, and puts the number box out
    await unlimited.check();
    await expect(field(page, "tree_work")).toBeDisabled();
    await expect(asText(page)).toHaveText(`Equivalent CLI command: rnl solve --solver-config 'limit="work",reroute_nets=true,tree_work=false,work=243750'`);
    await unlimited.uncheck();
    // the bounds of the table
    await field(page, "tree_work").fill("-1");
    await dialog(page).getByRole("button", { name: "OK" }).click();
    await expect(dialog(page).locator(".dialog-error")).toHaveText("tree_work must be at least 0.");
    await field(page, "tree_work").fill("81000");
    // the seed's limit searches no further: the row is hidden, its value kept (as the work's is, which a limit of the seed does not show either)
    await field(page, "limit").selectOption("seed");
    await expect(row).toBeHidden();
    await field(page, "limit").selectOption("work");
    await expect(row).toBeVisible();
    await expect(field(page, "tree_work")).toHaveValue("81000");
    await ok(page);
    expect(await viewer.stored("solve-config")).toEqual({ limit: "work", tree_work: 81000, work: 243750 });
    expect(await solved(page, viewer)).toEqual({ config: 'limit="work",reroute_nets=true,tree_work=81000,work=243750', timeall: null });
    expect((await viewer.calls("checkSettings")).at(-1)).toEqual(['limit="work",reroute_nets=true,tree_work=81000,work=243750']);
    // kept for the next time, still a number
    await open(page);
    await expect(set).toBeChecked();
    await expect(field(page, "tree_work")).toHaveValue("81000");
    await set.uncheck();
    await ok(page);
    expect(await viewer.stored("solve-config")).toEqual({ limit: "work", work: 243750 });
  });

  test("the weights of a crossing and of a bend are two boxes of one array", async ({ page, viewer }) => {
    await open(page);
    const row = setting(page, "lines_weights");
    const crossing = field(page, "lines_weights crossing");
    const bend = field(page, "lines_weights bend");
    const refusal = dialog(page).locator(".dialog-error");
    // lines: a box for each weight, named as the table names them, with the defaults
    await expect(row).toBeVisible();
    await expect(row.locator(".settings-element")).toHaveText(["crossing", "bend"]);
    await expect(crossing).toHaveValue("1");
    await expect(bend).toHaveValue("4");
    await expect(asText(page)).toHaveText("Equivalent CLI command: rnl solve --solver-config 'reroute_nets=true'");
    // the weights are given as one array, in the order of the table, and as the CLI writes it
    await crossing.fill("2");
    await bend.fill("3");
    await expect(asText(page)).toHaveText(`Equivalent CLI command: rnl solve --solver-config 'lines_weights=[2,3],reroute_nets=true'`);
    // out of the bounds of each, or not a number, is refused where it is, in the words of the box
    await bend.fill("1001");
    await dialog(page).getByRole("button", { name: "OK" }).click();
    await expect(refusal).toHaveText("lines_weights bend must be at most 1000.");
    await crossing.fill("");
    await dialog(page).getByRole("button", { name: "OK" }).click();
    await expect(refusal).toHaveText("lines_weights crossing must be a number.");
    await crossing.fill("2.5");
    await dialog(page).getByRole("button", { name: "OK" }).click();
    await expect(refusal).toHaveText("lines_weights crossing must be a whole number.");
    // both 0 is the solver's to refuse: its words are shown at the setting
    await page.evaluate(() => (window.fakeShell.settingErrors = [{ key: "lines_weights", message: "lines_weights must not be [0, 0]." }]));
    await crossing.fill("0");
    await bend.fill("0");
    await dialog(page).getByRole("button", { name: "OK" }).click();
    await expect(refusal).toHaveText("lines_weights must not be [0, 0].");
    await expect(row).toHaveClass(/refused/);
    await page.evaluate(() => (window.fakeShell.settingErrors = []));
    await crossing.fill("2");
    await bend.fill("3");
    await expect(crossing).toHaveValue("2");
    await ok(page);
    expect(await viewer.stored("solve-config")).toEqual({ lines_weights: [2, 3] });
    expect(await solved(page, viewer)).toEqual({ config: "lines_weights=[2,3],reroute_nets=true", timeall: null });
    expect((await viewer.calls("checkSettings")).at(-1)).toEqual(["lines_weights=[2,3],reroute_nets=true"]);
    // the weights the table gives as the default are no change at all
    await open(page);
    await expect(crossing).toHaveValue("2");
    await expect(bend).toHaveValue("3");
    await crossing.fill("1");
    await bend.fill("4");
    await ok(page);
    expect(await viewer.stored("solve-config")).toEqual({});
  });

  test("an array of numbers in a table that does not say how long it is has a box for each number of its default", async ({ page }) => {
    await page.evaluate(() => (window.fakeShell.tableWithoutLengths = true));
    await open(page);
    await expect(field(page, "lines_weights 1")).toHaveValue("1");
    await expect(field(page, "lines_weights 2")).toHaveValue("4");
    await expect(setting(page, "lines_weights").locator("input[type=number]")).toHaveCount(2);
  });

  test("the objectives move up and down, and the order is what the solver gets", async ({ page, viewer }) => {
    await open(page);
    await expect(objective(page, "crowding").getByRole("button", { name: "Move up: crowding" })).toBeDisabled();
    await expect(objective(page, "wire_over_symbol").getByRole("button", { name: "Move down: wire_over_symbol" })).toBeDisabled();
    // misleading, turned on where it is, the third, goes up past overlaps, keeping the focus, and then past crowding to the
    // top, where it goes up no further
    await objective(page, "misleading").getByLabel("misleading is on").check();
    await expect(asText(page)).toContainText('objectives="crowding,misleading"');
    const up = objective(page, "misleading").getByRole("button", { name: "Move up: misleading" });
    await up.click();
    await expect(up).toBeFocused();
    await up.click();
    await expect(up).toBeDisabled();
    expect(await order(page)).toEqual([["misleading", true], ["crowding", true], ["overlaps", false], ["wire_over_symbol", false]]);
    await expect(asText(page)).toContainText('objectives="misleading,crowding"');
    // an objective that is off can move too: wire_over_symbol goes to the top
    for (let k = 0; k < 3; k++) await objective(page, "wire_over_symbol").getByRole("button", { name: "Move up: wire_over_symbol" }).click();
    expect((await order(page))[0]).toEqual(["wire_over_symbol", false]);
    await ok(page);
    expect(await viewer.stored("solve-config")).toEqual({ objectives: "misleading,crowding" });
    expect((await solved(page, viewer)).config).toBe('objectives="misleading,crowding",reroute_nets=true');
    // moved back, they are the defaults again, and nothing is kept for them
    await open(page);
    await expect(objective(page, "wire_over_symbol")).toHaveClass(/off/);
    await expect(objective(page, "misleading").locator(".objective-level")).toHaveText("1");
    await expect(objective(page, "crowding").locator(".objective-level")).toHaveText("2");
    await dialog(page).getByRole("button", { name: "Restore Defaults" }).click();
    await ok(page);
    expect(await viewer.stored("solve-config")).toEqual({});
  });

  test("objectives are turned on and off, and the solver gets those that are on", async ({ page, viewer }) => {
    await open(page);
    await objective(page, "crowding").getByLabel("crowding is on").uncheck();
    await objective(page, "overlaps").getByLabel("overlaps is on").check();
    await objective(page, "misleading").getByLabel("misleading is on").check();
    await expect(objective(page, "crowding")).toHaveClass(/off/);
    await expect(objective(page, "crowding").locator(".objective-level")).toHaveText("off");
    // the levels count the objectives that are on, where they are
    await expect(objective(page, "overlaps").locator(".objective-level")).toHaveText("1");
    await expect(objective(page, "misleading").locator(".objective-level")).toHaveText("2");
    const on = ["overlaps", "misleading"];
    await expect(asText(page)).toContainText(`objectives="${on.join(",")}"`);
    await ok(page);
    expect((await solved(page, viewer)).config).toBe(`objectives="${on.join(",")}",reroute_nets=true`);
    // all of them off is no objective at all: the line layout ranks by its fixed ranks and lines_order alone
    await open(page);
    for (const name of on) await objective(page, name).getByLabel(`${name} is on`).uncheck();
    await expect(asText(page)).toContainText('objectives="none"');
    await ok(page);
    expect((await solved(page, viewer)).config).toBe('objectives="none",reroute_nets=true');
  });

  test("objectives share a level with weights, and the level has a tolerance", async ({ page, viewer }) => {
    await open(page);
    // the first objective has no level above to join, and an objective that is off has no weight to set
    await expect(objective(page, "crowding").getByLabel("with the one above")).toBeHidden();
    await expect(objective(page, "overlaps").getByLabel("weight")).toBeDisabled();
    for (const name of OFF) await objective(page, name).getByLabel(`${name} is on`).check();
    // misleading joins overlaps, the objective above it, with the weight 2; the level has a tolerance
    await objective(page, "misleading").getByLabel("with the one above").check();
    await objective(page, "misleading").getByLabel("weight").fill("2");
    await objective(page, "overlaps").getByLabel("equal within").fill("0.5");
    await expect(objective(page, "misleading").locator(".objective-level")).toHaveText("+");
    await expect(objective(page, "wire_over_symbol").locator(".objective-level")).toHaveText("3");
    // only the objective that begins a level has a tolerance of the level
    await expect(objective(page, "misleading").getByLabel("equal within")).toBeHidden();
    const shared = "crowding,overlaps+misleading*2~0.5,wire_over_symbol";
    await expect(asText(page)).toContainText(`objectives="${shared}"`);
    await ok(page);
    expect((await viewer.stored("solve-config")).objectives).toBe(shared);
    // shown again as it was kept
    await open(page);
    await expect(objective(page, "misleading").getByLabel("with the one above")).toBeChecked();
    await expect(objective(page, "misleading").getByLabel("weight")).toHaveValue("2");
    await expect(objective(page, "overlaps").getByLabel("equal within")).toHaveValue("0.5");
    await objective(page, "misleading").getByRole("button", { name: "Move up: misleading" }).click();
    await expect(objective(page, "misleading").locator(".objective-level")).toHaveText("+");
    await expect(objective(page, "overlaps").locator(".objective-level")).toHaveText("2");
    await dialog(page).getByRole("button", { name: "Cancel" }).click();
    await dialogGone(page);
    // Cancel kept the first order
    expect((await viewer.stored("solve-config")).objectives).toContain("overlaps+misleading*2~0.5");
  });

  test("the ranking of the lines layout is a list of its own: the fixed ranks stay, the items are turned on and off and ordered", async ({ page, viewer }) => {
    await open(page);
    const row = setting(page, "lines_order");
    const FIXED = ["complete", "facts", "false_joins", "low_facts", "groups", "routed", "merge", "annotations", "rules"];
    const ITEMS = ["current", "crossings_and_bends", "hidden_ports", "mirror_pairs", "dots_near_pins", "length", "symbol_lines", "wire_lines", "area"];
    // the default: the fixed ranks, then the items that are on, in the solver's order, and rail_heights, which is off, last
    await expect(row.locator(".dialog-note").first()).toContainText("The lines layout ranks the drawings it makes in this order");
    expect(await ranks(page)).toEqual([...FIXED.map((n) => [n, "fixed"]), ...ITEMS.map((n) => [n, true]), ["rail_heights", false]]);
    // a fixed rank does not move and is not turned off; the rules rank is marked
    await expect(objective(page, "rules", "lines_order")).toHaveClass(/rules/);
    await expect(objective(page, "rules", "lines_order").locator("input, button")).toHaveCount(0);
    await expect(objective(page, "complete", "lines_order").locator(".objective-what")).toHaveText("A drawing of the whole level made.");
    // the first item does not go up past the fixed ranks, and no item has a tolerance
    await expect(objective(page, "current", "lines_order").getByRole("button", { name: "Move up: current" })).toBeDisabled();
    await expect(objective(page, "rail_heights", "lines_order").getByRole("button", { name: "Move down: rail_heights" })).toBeDisabled();
    await expect(row.getByLabel("equal within")).toHaveCount(0);
    // the layer of the symbol rows and the wire lines is two items, joined, with weights
    await expect(objective(page, "symbol_lines", "lines_order").locator(".objective-level")).toHaveText("7");
    await expect(objective(page, "wire_lines", "lines_order").locator(".objective-level")).toHaveText("+");
    await expect(objective(page, "wire_lines", "lines_order").getByLabel("with the one above")).toBeChecked();
    await expect(asText(page)).toHaveText("Equivalent CLI command: rnl solve --solver-config 'reroute_nets=true'");
    // the wire lines weigh 2, the current is turned off, rail_heights is on after the area, and the area goes up past the length
    await objective(page, "wire_lines", "lines_order").getByLabel("weight").fill("2");
    await objective(page, "current", "lines_order").getByLabel("current is on").uncheck();
    await objective(page, "rail_heights", "lines_order").getByLabel("rail_heights is on").check();
    const up = objective(page, "area", "lines_order").getByRole("button", { name: "Move up: area" });
    await up.click();
    await up.click();
    await up.click();
    await expect(up).toBeFocused();
    const text = "crossings_and_bends,hidden_ports,mirror_pairs,dots_near_pins,area,length,symbol_lines+wire_lines*2,rail_heights";
    await expect(asText(page)).toHaveText(`Equivalent CLI command: rnl solve --solver-config 'lines_order="${text}",reroute_nets=true'`);
    await ok(page);
    expect(await viewer.stored("solve-config")).toEqual({ lines_order: text });
    expect(await solved(page, viewer)).toEqual({ config: `lines_order="${text}",reroute_nets=true`, timeall: null });
    expect((await viewer.calls("checkSettings")).at(-1)).toEqual([`lines_order="${text}",reroute_nets=true`]);
    // shown again as it was kept, the fixed ranks where they were
    await open(page);
    expect((await ranks(page)).map(([n]) => n)).toEqual([...FIXED, "crossings_and_bends", "hidden_ports", "mirror_pairs", "dots_near_pins", "area", "length", "symbol_lines", "wire_lines", "rail_heights", "current"]);
    await expect(objective(page, "current", "lines_order")).toHaveClass(/off/);
    await expect(objective(page, "wire_lines", "lines_order").getByLabel("weight")).toHaveValue("2");
    // none at all is none: the line layout ranks by nothing after its rules
    for (const [name, on] of await ranks(page)) if (on === true) await objective(page, name, "lines_order").getByLabel(`${name} is on`).uncheck();
    await expect(asText(page)).toContainText('lines_order="none"');
    // Restore Defaults is no change at all
    await dialog(page).getByRole("button", { name: "Restore Defaults" }).click();
    await ok(page);
    expect(await viewer.stored("solve-config")).toEqual({});
  });

  test("with one layout, both lists are shown, and no setting is hidden but by the values of the others", async ({ page }) => {
    await open(page);
    await expect(setting(page, "lines_order")).toBeVisible();
    await expect(setting(page, "objectives")).toBeVisible();
    for (const key of ["spacing_x", "spacing_y", "lines_weights", "virtual_weight", "join_trees", "reroute_nets", "junction", "grid", "tolerance", "limit", "seconds", "astar_expansions", "tree_work", "report_hints"]) {
      await expect(setting(page, key)).toBeVisible();
    }
    await expect(dialog(page).locator(".setting.unused, .objective.unused")).toHaveCount(0);
  });

  test("the time for the whole file is beside the settings, not one of them: kept on its own, given to a solve as timeall and not to the check", async ({ page, viewer }) => {
    await open(page);
    const box = dialog(page).locator("fieldset", { hasText: "Time for the whole file" });
    await expect(box).toHaveCount(1);
    // none to begin with: each level has its own limit
    await expect(field(page, "timeall")).toBeDisabled();
    await box.getByLabel("set").check();
    await field(page, "timeall").fill("0");
    await dialog(page).getByRole("button", { name: "OK" }).click();
    await expect(dialog(page).locator(".dialog-error")).toHaveText("timeall must be a positive number of seconds.");
    await field(page, "timeall").fill("90");
    await expect(asText(page)).toHaveText("Equivalent CLI command: rnl solve --timeall 90 --solver-config 'reroute_nets=true'");
    await field(page, "spacing_x").fill("2");
    await expect(asText(page)).toHaveText("Equivalent CLI command: rnl solve --timeall 90 --solver-config 'reroute_nets=true,spacing_x=2'");
    await ok(page);
    expect(await viewer.stored("solve-timeall")).toBe(90);
    expect(await viewer.stored("solve-config")).toEqual({ spacing_x: 2 });
    // the solver is asked about the settings alone (rnl solve --check refuses a time for the file)
    expect((await viewer.calls("checkSettings")).at(-1)).toEqual(["reroute_nets=true,spacing_x=2"]);
    expect(await solved(page, viewer)).toEqual({ config: "reroute_nets=true,spacing_x=2", timeall: 90 });
    // what was kept shows again, and Restore Defaults takes it away
    await open(page);
    await expect(field(page, "timeall")).toHaveValue("90");
    await dialog(page).getByRole("button", { name: "Restore Defaults" }).click();
    await expect(field(page, "timeall")).toBeDisabled();
    await ok(page);
    expect(await viewer.stored("solve-timeall")).toBeNull();
    expect(await solved(page, viewer)).toEqual({ config: "reroute_nets=true", timeall: null });
  });

  test("a value out of the bounds the table gives is refused where it is, and the solver's refusal is shown at its setting", async ({ page, viewer }) => {
    await open(page);
    await field(page, "spacing_x").fill("");
    await dialog(page).getByRole("button", { name: "OK" }).click();
    await expect(dialog(page).locator(".dialog-error")).toHaveText("spacing_x must be a number.");
    await field(page, "spacing_x").fill("2.5");
    await dialog(page).getByRole("button", { name: "OK" }).click();
    await expect(dialog(page).locator(".dialog-error")).toHaveText("spacing_x must be a whole number.");
    await field(page, "spacing_x").fill("-2");
    await dialog(page).getByRole("button", { name: "OK" }).click();
    await expect(dialog(page).locator(".dialog-error")).toHaveText("spacing_x must be at least -1.");
    await field(page, "spacing_x").fill("21");
    await dialog(page).getByRole("button", { name: "OK" }).click();
    await expect(dialog(page).locator(".dialog-error")).toHaveText("spacing_x must be at most 20.");
    await field(page, "spacing_x").fill("0");
    await field(page, "Positions are not rounded to a grid.").uncheck();
    await field(page, "grid").fill("0");
    await dialog(page).getByRole("button", { name: "OK" }).click();
    await expect(dialog(page).locator(".dialog-error")).toHaveText("grid must be more than 0.");
    await field(page, "grid").fill("1");
    await objective(page, "crowding").getByLabel("weight").fill("1.5");
    await dialog(page).getByRole("button", { name: "OK" }).click();
    await expect(dialog(page).locator(".dialog-error")).toHaveText("Weight of crowding must be a whole number.");
    await objective(page, "crowding").getByLabel("weight").fill("1");
    // nothing reached the solver or was kept while it would not do
    expect(await viewer.calls("checkSettings")).toEqual([]);
    expect(await viewer.stored("solve-config")).toBeNull();
    // what the solver itself says is wrong stays in the dialog, in its words, and marks its setting
    await page.evaluate(() => (window.fakeShell.settingErrors = [{ key: "tolerance", message: "the tolerance is not a number the solver takes" }]));
    await field(page, "tolerance").fill("0.5");
    await dialog(page).getByRole("button", { name: "OK" }).click();
    await expect(dialog(page).locator(".dialog-error")).toHaveText("the tolerance is not a number the solver takes");
    await expect(setting(page, "tolerance")).toHaveClass(/refused/);
    await expect(setting(page, "spacing_x")).not.toHaveClass(/refused/);
    await expect(dialog(page)).toHaveCount(1);
    expect(await viewer.calls("checkSettings")).toEqual([["reroute_nets=true,tolerance=0.5"]]);
    expect(await viewer.stored("solve-config")).toBeNull();
    // and the dialog is usable again: a value that will do keeps it
    await page.evaluate(() => (window.fakeShell.settingErrors = []));
    await field(page, "tolerance").fill("0.001");
    await ok(page);
    expect(await viewer.stored("solve-config")).toEqual({ tolerance: 0.001 });
  });

  test("the settings stay for the next start", async ({ page, viewer }) => {
    await open(page);
    await field(page, "astar_expansions").fill("6000");
    await ok(page);
    await page.reload();
    await viewer.started();
    await viewer.idle();
    await open(page);
    await expect(field(page, "astar_expansions")).toHaveValue("6000");
    await dialog(page).getByRole("button", { name: "Cancel" }).click();
    await dialogGone(page);
    expect(await solved(page, viewer)).toEqual({ config: "astar_expansions=6000,reroute_nets=true", timeall: null });
  });

  test("the dialog says what the netlist and its packages give, from the last solve, which a value set here wins over", async ({ page, viewer }) => {
    await page.evaluate(() => {
      window.fakeShell.levelCheck = {
        settings: {
          grid: { value: 1, from: "default" },
          spacing_x: { value: 2, from: "header", at: "t4.sp:3" },
          objectives: { value: "overlaps", from: "package:style" },
          lines_weights: { value: [2, 3], from: "header", at: "t4.sp:4" },
          astar_expansions: { value: 8000, from: "command-line" },
        },
        warnings: [],
        errors: [],
      };
    });
    // before a solve there is nothing of the netlist to say
    await open(page);
    await expect(dialog(page).locator(".settings-given")).toHaveCount(0);
    await dialog(page).getByRole("button", { name: "Cancel" }).click();
    await dialogGone(page);
    await solved(page, viewer);
    await open(page);
    await expect(dialog(page).locator(".settings-given-list li")).toHaveText([
      "spacing_x = 2 (header, t4.sp:3)",
      'objectives = "overlaps" (package:style)',
      "lines_weights = [2,3] (header, t4.sp:4)",
    ]);
    // the settings of the default and of the command line are not the netlist's
    await expect(dialog(page).locator(".settings-given")).not.toContainText("grid");
    await expect(dialog(page).locator(".settings-given")).not.toContainText("astar_expansions");
  });

  test("a setting the solver does not take is an error of the solve, told apart from a solve that failed", async ({ page, viewer }) => {
    await page.evaluate(() => {
      window.fakeShell.levelCheck = {
        settings: {},
        warnings: [{ key: "tolerance", message: "ignored" }],
        errors: [{ key: "seconds", message: "the seconds must be a number", refused: 0 }],
      };
    });
    await solved(page, viewer);
    // the solve was shown: a preview, with the report; the status says how many errors the settings have
    await expect(page.locator("#preview-badge")).toBeVisible();
    await expect(page.locator("#solve-step")).toContainText("1 error in the settings: the solve went on without that value.");
    await expect(page.locator("#solve-counts")).toContainText("1 error in the settings");
    // the report lists them under Settings, each with the key it is about
    const group = page.locator("#solve-report .solve-group", { hasText: "Settings (2)" });
    await expect(group.locator(".solve-line .st")).toHaveText(["seconds", "tolerance"]);
    await expect(group.locator(".solve-line.error .msg")).toHaveText("the seconds must be a number");
    await expect(group.locator(".solve-line.warning .msg")).toHaveText("ignored");
    // a solve that failed is another thing: no preview, and a dialog says why
    await page.evaluate(() => (window.fakeShell.solveFail = "nothing was solved"));
    await page.evaluate(() => window.viewer.command("solve-close"));
    await expect(page.locator("#preview-badge")).toBeHidden();
    await expect(page.locator("body")).not.toHaveClass(/busy/);
    await page.evaluate(() => window.viewer.command("solve"));
    await expect(dialog(page)).toContainText("The netlist could not be solved: nothing was solved");
  });

  test.describe("a ranking kept with a layer in another order", () => {
    test.use({ keptSettings: { "solve-config": { lines_order: "current,wire_lines+symbol_lines*2,area" } } });

    test("is shown as written, and is written by the names of its layer", async ({ page, viewer }) => {
      await open(page);
      expect((await ranks(page)).slice(9, 13)).toEqual([["current", true], ["wire_lines", true], ["symbol_lines", true], ["area", true]]);
      await expect(objective(page, "symbol_lines", "lines_order").getByLabel("weight")).toHaveValue("2");
      await ok(page);
      expect(await viewer.stored("solve-config")).toEqual({ lines_order: "current,symbol_lines*2+wire_lines,area" });
    });
  });

  test.describe("a ranking that is the default in another order of its layer", () => {
    test.use({ keptSettings: { "solve-config": { lines_order: "current,crossings_and_bends,hidden_ports,mirror_pairs,dots_near_pins,length,wire_lines+symbol_lines,area" } } });

    test("is no change at all", async ({ page, viewer }) => {
      await open(page);
      await expect(asText(page)).toHaveText("Equivalent CLI command: rnl solve --solver-config 'reroute_nets=true'");
      await ok(page);
      expect(await viewer.stored("solve-config")).toEqual({});
    });
  });

  test.describe("objectives kept in tiers", () => {
    test.use({ keptSettings: { "solve-config": { objectives: "overlaps,misleading+crowding" } } });

    test("are shown as kept, and given as kept", async ({ page, viewer }) => {
      await open(page);
      expect(await order(page)).toEqual([["overlaps", true], ["misleading", true], ["crowding", true], ["wire_over_symbol", false]]);
      await expect(objective(page, "overlaps").locator(".objective-level")).toHaveText("1");
      await expect(objective(page, "misleading").locator(".objective-level")).toHaveText("2");
      await expect(objective(page, "crowding").locator(".objective-level")).toHaveText("+");
      await expect(asText(page)).toHaveText(`Equivalent CLI command: rnl solve --solver-config 'objectives="overlaps,misleading+crowding",reroute_nets=true'`);
      await ok(page);
      expect(await viewer.stored("solve-config")).toEqual({ objectives: "overlaps,misleading+crowding" });
      expect((await solved(page, viewer)).config).toBe('objectives="overlaps,misleading+crowding",reroute_nets=true');
      expect((await viewer.calls("checkSettings")).at(-1)).toEqual(['objectives="overlaps,misleading+crowding",reroute_nets=true']);
    });
  });
});

// The viewers' own defaults over the solver's, the same in every shell (solve-settings.js): each net is routed again,
// which `rnl solve` and the solver do not do by default. The dialog shows them as the defaults; a solve is given what
// differs from the solver's own.
test.describe("the viewers route each net again, which rnl solve does not do by default", () => {
  test("a solve is given the viewers' default, before the dialog is ever shown, and the dialog shows it as the default", async ({ page, viewer }) => {
    await viewer.open(T4, DESKTOP);
    expect(await solved(page, viewer)).toEqual({ config: "reroute_nets=true", timeall: null });
    // (nothing changed: the table is not asked for before the solve)
    expect(await viewer.calls("solverTable")).toEqual([]);
    await open(page);
    // (a check box of its own, which WebKit once drew with no width)
    await expect(field(page, "reroute_nets")).toBeVisible();
    await expect(field(page, "reroute_nets")).toBeChecked();
    await expect(asText(page)).toHaveText("Equivalent CLI command: rnl solve --solver-config 'reroute_nets=true'");
    await field(page, "spacing_x").fill("2");
    await expect(asText(page)).toHaveText("Equivalent CLI command: rnl solve --solver-config 'reroute_nets=true,spacing_x=2'");
    await ok(page);
    // kept: what differs from the dialog's defaults; given: the viewers' default with it
    expect(await viewer.stored("solve-config")).toEqual({ spacing_x: 2 });
    expect((await viewer.calls("checkSettings")).at(-1)).toEqual(["reroute_nets=true,spacing_x=2"]);
    expect(await solved(page, viewer)).toEqual({ config: "reroute_nets=true,spacing_x=2", timeall: null });
  });

  test("turned off, it is kept off and the solver's own default is given, as nothing; Restore Defaults turns it on again", async ({ page, viewer }) => {
    await viewer.open(T4, DESKTOP);
    await open(page);
    await field(page, "reroute_nets").uncheck();
    await expect(asText(page)).toHaveText("The defaults of rnl solve.");
    await ok(page);
    expect(await viewer.stored("solve-config")).toEqual({ reroute_nets: false });
    expect((await viewer.calls("checkSettings")).at(-1)).toEqual([""]);
    expect(await solved(page, viewer)).toEqual({ config: "", timeall: null });
    await open(page);
    await expect(field(page, "reroute_nets")).not.toBeChecked();
    await dialog(page).getByRole("button", { name: "Restore Defaults" }).click();
    await expect(field(page, "reroute_nets")).toBeChecked();
    await ok(page);
    expect(await viewer.stored("solve-config")).toEqual({});
    expect(await solved(page, viewer)).toEqual({ config: "reroute_nets=true", timeall: null });
  });

  test("settings kept before keep their values, and the viewers' default joins them", async ({ page, viewer }) => {
    await viewer.keep({ "solve-config": { astar_expansions: 6000, spacing_x: 2 } });
    await viewer.open(T4, DESKTOP);
    expect(await solved(page, viewer)).toEqual({ config: "astar_expansions=6000,reroute_nets=true,spacing_x=2", timeall: null });
    expect(await viewer.stored("solve-config")).toEqual({ astar_expansions: 6000, spacing_x: 2 });
  });
});
