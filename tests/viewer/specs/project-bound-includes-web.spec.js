// A bound unit can read ordinary includes outside the top-level document. The selection
// must protect the source it actually read, including after a failed export and retry.
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { dialogGone, expect, test } from "../viewer.js";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

const top = "* Top\nX2 b 0 cell\n.end\n";
const cell = "* Cell\n.subckt cell a b\nRB a b 2k\n.ends\n";
const branch = cell.replace(".subckt", '.include "shared.inc"\n.subckt').replace("RB", "X3 a b leaf\nRB");
const leaf = "\ufeff* cell\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n";
const wrong = leaf.replace("13k", "97k");
const entry = "lib/tb/main.sp";
const target = "lib/b/cell.sp";
const choice = (page, name) => page.locator(".project-file").filter({ has: page.getByText(name, { exact: true }) }).locator("input");
const button = (page, name) => page.getByRole("dialog").getByRole("button", { name, exact: true });
const editor = page => page.locator("#source textarea:visible");

async function start(page) {
  await page.route("https://rich-netlist.github.io/rnl-packages/**", route => route.abort());
  await page.addInitScript(() => Object.defineProperty(window, "showSaveFilePicker", { value: undefined }));
  await page.goto(process.env.RNL_WEB_URL + "/index.html");
  await expect(page.locator("#menubar")).toBeVisible();
}

async function ready(page) {
  await expect.poll(() => page.evaluate(async () => Boolean(window.viewer?.doc)
    && !(await import("./open.js")).isLoading() && !(await import("./pool.js")).isLibraryChanging())).toBe(true);
}

async function openWith(page, id, file) {
  await page.getByRole("menuitem", { name: "File", exact: true }).click();
  if (["open", "open-url", "open-project", "open-library", "load-manifest", "load-clipboard"].includes(id)) {
    await page.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
  } else if (["include-file", "include-folder", "add-path-subfolders", "include-library"].includes(id)) {
    await page.locator('#menubar .menu-item.opens', { hasText: 'Add to Library' }).hover();
  }
  const chooser = page.waitForEvent("filechooser");
  await page.locator('[data-id="' + id + '"]').click();
  if (id === "open-library") {
    // In WebKit setting a folder's files may never return even after the page receives them.
    const setting = (await chooser).setFiles(file).catch(() => {});
    await Promise.race([setting, new Promise(resolve => setTimeout(resolve, 3000))]);
  } else {
    await (await chooser).setFiles(file);
  }
  await ready(page);
}

const currentLevel = page => page.evaluate(async () => window.viewer.doc.levels[(await import("./state.js")).current]?.title);

async function visit(page, steps) {
  for (const [name, level, resistor, line] of steps) {
    await page.evaluate(async name => {
      const index = window.viewer.doc.objects.findIndex(o => o.kind === "instance" && o.name === name);
      if (index < 0) throw new Error("Missing " + name);
      (await import("./selection.js")).select(index);
      window.viewer.command("descend");
    }, name);
    await expect.poll(() => currentLevel(page)).toBe(level);
    await ready(page);
    // Both values can be in the ZIP. Check the resistor in the level we reached.
    expect(await page.evaluate(([name, level]) => {
      const { objects, files } = window.viewer.doc;
      const obj = objects.find(o => o.kind === "instance" && o.name === name && o.level_title === level);
      const [file, first] = obj.lines;
      return files[file].text.split(/\r?\n/)[first - 1];
    }, [resistor, level])).toBe(line);
  }
}

async function include(page, name, text) {
  await page.locator("#include-input").setInputFiles({ name, mimeType: "text/plain", buffer: Buffer.from(text) });
  await expect(page.locator('.pool-row[data-path="/' + name + '"]')).toHaveCount(1);
}

async function library(page, info, { body = branch, files = {}, search = false, chain = false, extras = {} }) {
  test.setTimeout(90000);
  await start(page);
  const units = {
    tb: { dir: "tb", entry: "main.sp", uses: { cell: "b" } },
    b: { dir: "b", entry: "cell.sp", definitions: ["cell"] },
  };
  if (chain) {
    units.b.uses = { leaf: "c" };
    units.c = { dir: "c", entry: "leaf.sp", definitions: ["leaf"] };
  }
  const manifest = { format: 2, entries: ["tb"], units };
  if (search) manifest.searchPaths = ["models"];
  const original = { "lib/rnl-library.json": JSON.stringify(manifest), [entry]: top, [target]: body, ...files };
  for (const [name, text] of Object.entries(original)) {
    const file = info.outputPath(name);
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, text);
  }
  for (const name of Object.keys(files)) {
    if (name.startsWith("lib/")) continue;
    // The page has the folder once its file is listed; in WebKit setting a folder's files may never return.
    const setting = page.locator("#folder-input").setInputFiles(info.outputPath(path.dirname(name))).catch(() => {});
    await expect(page.locator('.pool-row[data-path="/' + name + '"]')).toHaveCount(1);
    await Promise.race([setting, new Promise(resolve => setTimeout(resolve, 3000))]);
  }
  for (const [name, text] of Object.entries(extras)) await include(page, name, text);
  await openWith(page, "open-library", info.outputPath("lib"));
  const steps = [["X2", body.includes(".subckt CELL") ? "CELL" : "cell", "RB", "RB a b 2k"]];
  if (body.includes("X3")) steps.push(["X3", "leaf", "R2", "R2 a b 13k"]);
  if (chain) steps.push(["X4", "tip", "R4", "R4 a b 7k"]);
  await visit(page, steps);
  for (let i = steps.length - 1; i >= 0; i--) {
    await page.evaluate(() => window.viewer.command("ascend"));
    await expect.poll(() => currentLevel(page)).toBe(i ? steps[i - 1][1] : "main.sp");
    await ready(page);
  }
  const downloads = [];
  page.on("download", d => downloads.push(d));
  return { original, steps, downloads };
}

async function review(page, required) {
  await page.evaluate(() => { window.viewer.command("save-project"); });
  await expect(page.locator("dialog[open] .project-files")).toBeVisible();
  await expect(page.locator(".project-file input:not(:checked)")).toHaveCount(0);
  for (const name of new Set([entry, target, ...required])) {
    await expect(choice(page, name)).toBeChecked();
    await expect(choice(page, name)).toBeDisabled();
  }
}

async function submit(page) {
  const alert = page.locator(".project-conflict:visible");
  await expect(alert).toHaveCount(0);
  await button(page, "Download").click();
  await expect.poll(async () => await alert.count() > 0 || await page.locator("dialog.dialog").count() === 0).toBe(true);
  return alert.count();
}

async function archive(page, info, state, name, expected) {
  const { downloads, steps } = state;
  const count = downloads.length;
  expect(await submit(page)).toBe(0);
  await dialogGone(page);
  await expect.poll(() => downloads.length).toBe(count + 1);
  const zip = info.outputPath(name + ".zip");
  await downloads[count].saveAs(zip);
  const { manifest, members } = await page.evaluate(async bytes => {
    const files = (await import("./zip.js")).readZip(new Uint8Array(bytes));
    const manifest = JSON.parse(new TextDecoder().decode(await files.get("rnl-project.json").read()));
    const members = {};
    for (const f of manifest.files) members[f.path] = [...await files.get(f.member ?? f.path).read()];
    if (files.size !== manifest.files.length + 1) throw new Error("Unexpected ZIP members");
    return { manifest, members };
  }, [...fs.readFileSync(zip)]);
  expect(manifest.entry).toBe(entry);
  expect(Object.keys(members).sort()).toEqual(Object.keys(expected).sort());
  for (const f of manifest.files) {
    const bytes = Buffer.from(members[f.path]);
    expect(bytes).toEqual(Buffer.from(expected[f.path]));
    expect(bytes.length).toBe(f.size);
    expect(createHash("sha256").update(bytes).digest("hex")).toBe(f.sha256);
  }
  const next = await page.context().newPage();
  try {
    await start(next);
    await openWith(next, "open-project", zip);
    await visit(next, steps);
  } finally { await next.close(); }
  return manifest.pool;
}

test("Dual keeps the first pool provider through default export and manual deselection", async ({ page }, info) => {
  const files = { "a/shared.inc": leaf, "z/shared.inc": wrong };
  const state = await library(page, info, { files });
  const first = "a/shared.inc", last = "z/shared.inc";
  await review(page, [first]);
  const pool = await archive(page, info, state, "all", state.original);
  expect(pool.filter(p => p.endsWith("shared.inc"))).toEqual([first, last]);
  await review(page, [first]);
  await choice(page, last).uncheck();
  const kept = { ...state.original };
  delete kept[last];
  expect(await archive(page, info, state, "cut", kept)).not.toContain(last);
});

test("the top and bound cell share one original pool file even with another identical candidate", async ({ page }, info) => {
  const first = "a/shared.inc", last = "z/shared.inc";
  const files = { [entry]: top.replace("X2", '.include "shared.inc"\nX2'), [first]: leaf, [last]: leaf };
  const spare = "unused.inc";
  const state = await library(page, info, { files, extras: { [spare]: "* unrelated\n" } });
  await review(page, [first]);
  await expect(choice(page, last)).toBeEnabled();
  await choice(page, spare).uncheck();
  await expect(choice(page, first)).toBeChecked();
  await expect(choice(page, last)).toBeChecked();
  const pool = await archive(page, info, state, "same-source", state.original);
  expect(pool.filter(p => p.endsWith("shared.inc"))).toEqual([first, last]);
});

test("BranchSearch promotes the library search result to a required project dependency", async ({ page }, info) => {
  const file = "lib/models/shared.inc";
  const state = await library(page, info, { search: true, files: { [file]: leaf } });
  await review(page, [file]);
  expect(await archive(page, info, state, "search", state.original)).toContain(file);
});

test("a nested uses binding keeps its own ordinary include through X2, X3 and X4", async ({ page }, info) => {
  const file = "lib/c/tip.inc";
  const files = {
    "lib/c/leaf.sp": leaf.replace(".subckt", '.include "tip.inc"\r\n.subckt').replace("R2", "X4 a b tip\r\nR2"),
    [file]: "* Tip\n.subckt tip a b\nR4 a b 7k\n.ends\n",
  };
  const state = await library(page, info, { chain: true, body: branch.replace('.include "shared.inc"\n', ""), files });
  await review(page, ["lib/c/leaf.sp", file]);
  await archive(page, info, state, "chain", state.original);
});

test("SPICE CELL definition retains its binding to cell without a competing definition", async ({ page }, info) => {
  const state = await library(page, info, { body: cell.replace("cell", "CELL") });
  await review(page, []);
  await archive(page, info, state, "caps", state.original);
});

for (const caps of [false, true]) {
  test(caps ? "CapsSmallWrong rejects a second definition even when the bound spelling differs"
    : "BranchSwap cannot drop a required relative include after a blocked export", async ({ page }, info) => {
    const file = "lib/b/shared.inc";
    const conflict = "wrong.inc";
    const competing = cell.replace("2k", "99k");
    const state = await library(page, info, caps ? {
      body: cell.replace("cell", "CELL"), extras: { [conflict]: competing },
    } : { files: { [file]: leaf }, extras: { "shared.inc": wrong } });
    const required = caps ? target : file;
    if (!caps) {
      // The relative include wins over the unrelated pool file, even with both checked.
      await review(page, [file]);
      await expect(choice(page, "shared.inc")).toBeEnabled();
      await archive(page, info, state, "relative", { ...state.original, "shared.inc": wrong });
      await review(page, [file]);
      await choice(page, "shared.inc").uncheck();
      await archive(page, info, state, "relative-cut", state.original);

      // An ambiguous cell is a real conflict. Dropping the unrelated 97k row must not bypass it.
      await include(page, conflict, competing);
      await ready(page);
    }
    const prior = state.downloads.length;
    const blocked = async () => {
      await review(page, [required]);
      await expect(choice(page, conflict)).toBeEnabled();
      expect(await submit(page)).toBe(1);
      await expect(page.locator(".project-conflict")).toContainText(conflict);
      await expect(page.locator(".project-conflict")).toContainText(target);
      await expect(choice(page, required)).toBeChecked();
      await expect(choice(page, required)).toBeDisabled();
      await expect(choice(page, conflict)).toBeChecked();
      expect(state.downloads).toHaveLength(prior);
    };
    const cancel = async () => {
      await button(page, "Cancel").click();
      await dialogGone(page);
      expect(state.downloads).toHaveLength(prior);
    };
    await blocked();
    await cancel();
    const draft = top.replace("X2 b", "X2 c");
    await page.locator("#tab-netlist").click();
    await page.keyboard.press("Control+q");
    await editor(page).fill(draft);
    const unchanged = async () => {
      await expect(editor(page)).toHaveValue(draft);
      expect(await page.evaluate(() => window.viewer.edits)).toMatchObject({ unsaved: ["main.sp"], unapplied: ["main.sp"] });
      expect(fs.readFileSync(info.outputPath(entry), "utf8")).toBe(top);
    };
    await blocked();
    await cancel();
    await unchanged();
    await blocked();
    if (!caps) {
      await choice(page, "shared.inc").uncheck();
      expect(await submit(page)).toBe(1);
      await expect(page.locator(".project-conflict")).toContainText(conflict);
      await expect(choice(page, file)).toBeChecked();
      await expect(choice(page, file)).toBeDisabled();
      expect(state.downloads).toHaveLength(prior);
    }
    await choice(page, conflict).uncheck();
    await archive(page, info, state, "corrected", { ...state.original, [entry]: draft });
    await unchanged();
  });
}
