// The agent API, `window.rnlViewer` (agent-api.js): the commands this shell offers, each with what an agent may do with
// it; a command run by its id, as its menu item runs it, and the reasons it is not; the commands that only an agent
// runs (go-level, select, find, set-setting); what the page shows, and the changes of it; and the line that tells a
// person what an agent ran.

import { dialogGone, expect, test } from "../viewer.js";

const DESKTOP = { platform: "desktop" };

/** Run a command through the agent API, and what it gave. */
const run = (page, id, args) => page.evaluate(([id, args]) => window.rnlViewer.run(id, args), [id, args]);
const state = (page) => page.evaluate(() => window.rnlViewer.state());

test("the commands of this shell, each with its label, its menu and what an agent may do with it", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", DESKTOP);
  const list = await page.evaluate(() => window.rnlViewer.commands());
  const byId = new Map(list.map((c) => [c.id, c]));
  expect(byId.get("toggle-usages")).toMatchObject({ label: "Show Usages", menu: "View", keys: ["Ctrl+R"], check: true, checked: false, agent: "run", args: null });
  expect(byId.get("solve-settings")).toMatchObject({ label: "Settings", menu: "Solve", agent: "person" });
  expect(byId.get("save-as")).toMatchObject({ agent: "args", args: { path: "path", overwrite: "boolean?" } });
  expect(byId.get("go-level")).toMatchObject({ label: "Show Circuit", menu: null, agent: "args", args: { name: "string" } });
  expect(byId.get("language-en")).toMatchObject({ agent: "run", check: true });
  // the web's own commands are not this shell's
  expect(byId.has("open-url")).toBe(false);
  expect(list.every((c) => ["run", "args", "person"].includes(c.agent))).toBe(true);
});

test("a command runs as its menu item does, and the person is told what an agent ran", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", DESKTOP);
  expect(await run(page, "toggle-usages")).toEqual({ ok: true, result: null });
  expect(await page.evaluate(() => window.viewer.checked("toggle-usages"))).toBe(true);
  await expect(page.locator("#note")).toHaveText("An agent ran Show Usages.");
  expect(await run(page, "toggle-usages", {})).toEqual({ ok: true, result: null });
  expect(await page.evaluate(() => window.viewer.checked("toggle-usages"))).toBe(false);
});

test("the reasons a command is not run", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", DESKTOP);
  expect(await run(page, "no-such-command")).toMatchObject({ ok: false, reason: "not-found" });
  expect(await run(page, "open-url")).toMatchObject({ ok: false, reason: "not-found" });
  expect(await run(page, "about")).toMatchObject({ ok: false, reason: "refused" });
  expect(await run(page, "fit", { x: 1 })).toMatchObject({ ok: false, reason: "invalid-args" });
  expect(await run(page, "go-level", {})).toMatchObject({ ok: false, reason: "invalid-args" });
  expect(await run(page, "go-level", { name: 3 })).toMatchObject({ ok: false, reason: "invalid-args" });
  // a path from an agent: only the local program's shell takes one (apps/local/tests/local.spec.mjs)
  expect(await run(page, "save-as", { path: "/out.sp" })).toMatchObject({ ok: false, reason: "refused" });
  // a path is a string
  expect(await run(page, "save-as", { path: 3 })).toMatchObject({ ok: false, reason: "invalid-args" });
  // all side panels hidden: Side Panels › Hide is greyed
  expect(await run(page, "toggle-netlist")).toMatchObject({ ok: true });
  expect(await run(page, "toggle-right-sidebar")).toMatchObject({ ok: true });
  expect(await run(page, "panel-hide")).toMatchObject({ ok: false, reason: "disabled" });
  expect(await run(page, "toggle-netlist")).toMatchObject({ ok: true });
  expect(await run(page, "panel-hide")).toMatchObject({ ok: true });
  // a dialog open for the person: the agent waits for it
  await page.evaluate(() => window.viewer.command("shortcuts"));
  await expect(page.locator("dialog.dialog")).toBeVisible();
  expect(await run(page, "fit")).toMatchObject({ ok: false, reason: "busy" });
  await page.keyboard.press("Escape");
  await dialogGone(page);
  expect(await run(page, "fit")).toMatchObject({ ok: true });
});

test("a command that asks the person is given back as waiting, with the dialog, which the state names too", async ({ page, viewer }) => {
  await viewer.open(undefined, DESKTOP);
  // Solve with no netlist open tells the person to open one first
  const answer = await run(page, "solve");
  expect(answer).toMatchObject({ ok: true, result: null, waiting: true, dialog: { title: "Solve" } });
  expect(answer.dialog.text).toContain("Open a netlist first");
  expect((await state(page))).toMatchObject({ busy: true, dialog: { title: "Solve" } });
  expect(await run(page, "fit")).toMatchObject({ ok: false, reason: "busy" });
  await page.keyboard.press("Escape");
  await dialogGone(page);
  expect((await state(page)).dialog).toBe(null);
});

test("go-level shows a circuit by its name, select an object by its, and the state says so", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", DESKTOP);
  const before = await state(page);
  expect(before).toMatchObject({ version: 1, file: { name: "04-hierarchy.sp" }, selected: null, busy: false, solve: { running: false, preview: false } });
  expect(before.circuits).toContain("amp");
  expect(await run(page, "go-level", { name: "amp" })).toEqual({ ok: true, result: null });
  await viewer.idle();
  expect((await state(page)).circuit).toBe("amp");
  expect(await run(page, "go-level", { name: "no-such-circuit" })).toMatchObject({ ok: false, reason: "not-found" });
  expect(await run(page, "select", { name: "M1" })).toEqual({ ok: true, result: null });
  expect((await state(page)).selected).toMatchObject({ name: "M1", circuit: "amp" });
  expect(await run(page, "select", { name: "M1", kind: "net" })).toMatchObject({ ok: false, reason: "not-found" });
  // the top level's instance: the circuit it is in is shown
  expect(await run(page, "select", { name: "X3" })).toMatchObject({ ok: true });
  await viewer.idle();
  expect((await state(page)).selected).toMatchObject({ name: "X3" });
  expect((await state(page)).circuit).not.toBe("amp");
});

test("find gives the places of a text in the netlist", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", DESKTOP);
  const { ok, result } = await run(page, "find", { text: "X2 b c" });
  expect(ok).toBe(true);
  expect(result.more).toBe(false);
  expect(result.found).toEqual([{ file: expect.stringContaining("04-hierarchy.sp"), line: 54, column: 1 }]);
  expect(await run(page, "find", { text: "" })).toMatchObject({ ok: false, reason: "invalid-args" });
});

test("set-setting changes the settings it names, and no others", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", DESKTOP);
  expect(await run(page, "set-setting", { key: "background", value: "dark" })).toEqual({ ok: true, result: { background: "dark" } });
  expect((await state(page)).settings.background).toBe("dark");
  expect(await run(page, "set-setting", { key: "grid", value: { shown: true, style: "lines" } })).toMatchObject({ ok: true });
  expect(await page.evaluate(() => window.viewer.grid)).toMatchObject({ shown: true, style: "lines" });
  expect(await run(page, "set-setting", { key: "grid", value: { style: "squares" } })).toMatchObject({ ok: false, reason: "invalid-args" });
  expect(await run(page, "set-setting", { key: "background", value: "blue" })).toMatchObject({ ok: false, reason: "invalid-args" });
  expect(await run(page, "set-setting", { key: "recent-files", value: [] })).toMatchObject({ ok: false, reason: "invalid-args" });
});

test("set-setting changes the solver's settings as Solve › Settings keeps them, after the solver checks them", async ({ page, viewer }) => {
  await viewer.open("T4-miller-conflicts", DESKTOP);
  expect(await run(page, "set-setting", { key: "solver", value: { seconds: 5 } })).toEqual({ ok: true, result: { solver: { seconds: 5 } } });
  expect((await state(page)).settings.solver).toEqual({ seconds: 5 });
  // the default again: nothing kept
  expect(await run(page, "set-setting", { key: "solver", value: { seconds: null } })).toEqual({ ok: true, result: { solver: {} } });
  expect(await run(page, "set-setting", { key: "solver", value: { no_such_setting: 1 } })).toMatchObject({ ok: false, reason: "invalid-args" });
  // what the solver refuses, in its words, and nothing kept
  await page.evaluate(() => (window.fakeShell.settingErrors = [{ key: "seconds", message: "seconds must be at most 3600." }]));
  const refused = await run(page, "set-setting", { key: "solver", value: { seconds: 99999 } });
  expect(refused).toMatchObject({ ok: false, reason: "invalid-args" });
  expect(refused.message).toContain("seconds must be at most 3600.");
  expect((await state(page)).settings.solver).toEqual({});
  expect(await run(page, "set-setting", { key: "timeall", value: 30 })).toEqual({ ok: true, result: { timeall: 30 } });
  expect(await run(page, "set-setting", { key: "timeall", value: -1 })).toMatchObject({ ok: false, reason: "invalid-args" });
  expect(await run(page, "set-setting", { key: "timeall", value: null })).toEqual({ ok: true, result: { timeall: null } });
});

test("a solve is done when run gives its answer, and the listeners hear of it", async ({ page, viewer }) => {
  await viewer.open("T4-miller-conflicts", DESKTOP);
  await page.evaluate(() => {
    window.heard = [];
    window.rnlViewer.on("changed", (s) => window.heard.push(s.solve.preview));
  });
  expect(await run(page, "solve")).toMatchObject({ ok: true });
  expect(await page.evaluate(() => document.body.classList.contains("solving"))).toBe(false);
  expect((await state(page)).solve).toEqual({ running: false, preview: true });
  expect(await page.evaluate(() => window.heard.includes(true))).toBe(true);
});

test("reload waits for the rebuild or preview solve before the next command runs", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", DESKTOP);
  await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const build = shell.build.bind(shell);
    window.fakeShell.next = "04-hierarchy-changed";
    shell.build = async (...args) => {
      await new Promise((resolve) => setTimeout(resolve, 120));
      return build(...args);
    };
  });
  expect(await run(page, "reload")).toMatchObject({ ok: true });
  expect((await state(page)).busy).toBe(false);
  expect(await run(page, "go-level", { name: "amp" })).toEqual({ ok: true, result: null });
  expect((await state(page)).circuit).toBe("amp");

  // while showing a solve preview, reload re-solves and waits until solving finishes
  await viewer.open("T4-miller-conflicts", DESKTOP);
  expect(await run(page, "solve")).toMatchObject({ ok: true });
  await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const solve = shell.solve.bind(shell);
    shell.solve = async (...args) => {
      await new Promise((resolve) => setTimeout(resolve, 120));
      return solve(...args);
    };
  });
  expect(await run(page, "reload")).toMatchObject({ ok: true });
  expect((await state(page)).solve).toEqual({ running: false, preview: true });
  expect(await run(page, "solve")).toMatchObject({ ok: true });
});
