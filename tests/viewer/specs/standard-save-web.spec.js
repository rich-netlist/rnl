// Real Worker and file downloads. Native save hooks below capture the exact snapshots
// a disk host would receive without writing any user files.
import fs from "node:fs";
import { expect, test } from "../viewer.js";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

const main = "* example\r\nR1 a 0 1k\n.end";
const pin = '@USE-PACKAGE(name="rnl-std-all", version="0.4")';
const command = (page, id) => page.evaluate(id => window.viewer.command(id), id);
const area = page => page.locator("#source .editor:not([hidden]) textarea");

async function open(page, text = main, extra = [], entry = "top.sp") {
  await page.route("https://rich-netlist.github.io/rnl-packages/**", route => route.abort());
  await page.goto(process.env.RNL_WEB_URL + "/index.html");
  await expect(page.locator("#menubar")).toBeVisible();
  await page.locator("#file-input").setInputFiles([[entry, text], ...extra].map(([name, value]) =>
    ({ name, mimeType: "text/plain", buffer: Buffer.from(value) })));
  await page.waitForFunction(() => window.viewer.doc && !document.body.classList.contains("busy"));
}

async function download(page) {
  const pending = page.waitForEvent("download");
  await command(page, "save");
  return fs.readFileSync(await (await pending).path(), "utf8");
}

test("saving edited text pins the entry once and it reopens with the preference off", async ({ page }) => {
  await open(page);
  await expect(page.locator("#include-std")).toBeChecked();
  expect(await page.evaluate(() => window.viewer.doc.files[0].text)).toBe(main);
  await command(page, "toggle-edit");
  await area(page).fill(main.replace("1k", "2k"));
  const saved = await download(page);
  expect(saved).toContain(pin);
  expect(saved.startsWith("* example\r\n")).toBe(true);
  expect(saved.endsWith("R1 a 0 2k\n.end")).toBe(true);
  await expect(area(page)).toHaveValue(saved.replaceAll("\r\n", "\n"));
  expect(await download(page)).toBe(saved);
  await command(page, "toggle-edit");
  await expect(area(page)).toBeHidden();
  await page.waitForFunction(() => !document.body.classList.contains("busy"));
  await command(page, "toggle-include-std");
  await expect(page.locator("#include-std")).not.toBeChecked();
  await page.waitForFunction(() => !document.body.classList.contains("busy"));
  await open(page, saved);
  await expect(page.locator("#include-std")).not.toBeChecked();
  expect(await download(page)).toBe(saved);
  await open(page);
  expect(await download(page)).toBe(main);
});

test("native snapshots prepare a clean Save As but never add the entry to a child save", async ({ page }) => {
  await open(page, '* top\n.include "part.inc"\n.end\n', [["part.inc", "* part\nR1 a 0 1k\n"]]);
  const result = await page.evaluate(async () => {
    const { prepareSaveFromHost } = await import("./editor.js");
    const { currentSource } = await import("./open.js");
    const edits = await import("./edits.js");
    const entry = currentSource().path;
    const [top, child] = window.viewer.doc.files;
    const copy = await prepareSaveFromHost(entry, [], { saveAs: true });
    edits.setText(child.path, child.text.replace("1k", "2k"));
    const files = edits.dirty();
    const prepared = await prepareSaveFromHost(entry, files);
    return { copy, top, prepared, files, dirty: edits.dirtyPaths(), path: child.path };
  });
  expect(result.copy).toHaveLength(1);
  expect(result.copy[0].text).toContain(pin);
  expect(result.copy[0].before).toBe(result.top.text);
  expect(result.prepared).toEqual(result.files);
  expect(result.dirty).toEqual([result.path]);
});

test("a direct comment write prepares only the entry and keeps the disk comparison", async ({ page }) => {
  const text = '* example\n* @RNL(type="header") { @VERSION("0.4") }\nR1 a 0 1k\n* @RNL(type="comment", id="c1", text="Review") {}\n.end\n';
  await open(page, text);
  const files = await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const { writeComment } = await import("./comment-files.js");
    let sent;
    shell.platform = "desktop";
    shell.save = async (_, files) => { sent = files; return { written: ["top.sp"] }; };
    await writeComment({ op: { op: "reply", to: "c1", text: "Checked" }, file: "top.sp", person: false });
    return sent;
  });
  expect(files).toHaveLength(1);
  expect(files[0].read).toBe(text);
  expect(files[0].text).toContain(pin);
  expect(files[0].text).toContain("Checked");
});

test("a native save acknowledgement cannot erase later input or change the pre-save baseline", async ({ page }) => {
  await open(page);
  const result = await page.evaluate(async () => {
    const { prepareSaveFromHost, savedFromHost } = await import("./editor.js");
    const { currentSource } = await import("./open.js");
    const edits = await import("./edits.js");
    const entry = currentSource().path;
    const [file] = window.viewer.doc.files;
    edits.setText(file.path, file.text.replace("1k", "2k"));
    const [prepared] = await prepareSaveFromHost(entry, edits.dirty());
    const pending = edits.dirty()[0];
    edits.setText(file.path, file.text.replace("1k", "3k"));
    await savedFromHost(entry, [prepared]);
    return { prepared, pending, later: edits.dirty()[0] };
  });
  expect(result.pending.text).toBe(result.prepared.before);
  expect(result.pending.read).toBe(main.replaceAll("\r\n", "\n"));
  expect(result.prepared.text).toContain(pin);
  expect(result.later.text).toContain("3k");
  expect(result.later.read).toBe(result.prepared.text.replaceAll("\r\n", "\n"));
});

test("native preparation freezes restored dependencies and acknowledges only its write set", async ({ page }) => {
  const top = '* top\n.include "part.inc"\nR1 a 0 1k\n.end\n';
  const off = '* off\n* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-all") {} }\n';
  await open(page, top, [["part.inc", off]]);
  const result = await page.evaluate(async () => {
    const { prepareSaveFromHost, savedFromHost } = await import("./editor.js");
    const { currentSource, applyEdits } = await import("./open.js");
    const edits = await import("./edits.js");
    const [main, child] = window.viewer.doc.files;
    const entry = currentSource().path;
    edits.setText(child.path, "* temporary\n");
    await applyEdits();
    edits.setText(child.path, child.text);
    edits.setText(main.path, main.text.replace("1k", "23k"));
    (await import("./shell.js")).shell.platform = "desktop";
    const writes = edits.dirty();
    const saving = prepareSaveFromHost(entry, writes);
    edits.setText(child.path, "* later\n");
    edits.setText(main.path, main.text.replace("1k", "47k"));
    const prepared = await saving;
    await savedFromHost(entry, prepared);
    return { writes, prepared, later: edits.dirty() };
  });
  expect(result.writes).toHaveLength(1);
  expect(result.prepared).toEqual(result.writes);
  expect(result.prepared[0]).toMatchObject({ text: top.replace("1k", "23k"), read: top });
  expect(result.later).toMatchObject([
    { text: top.replace("1k", "47k"), read: top.replace("1k", "23k") },
    { text: "* later\n", read: off },
  ]);
});

test("a failed disk comparison leaves both the editor text and its baseline untouched", async ({ page }) => {
  await open(page);
  await command(page, "toggle-edit");
  const edited = main.replace("1k", "2k");
  // Type logical lines. The buffer restores each original line ending for disk.
  const draft = edited.replaceAll("\r\n", "\n");
  await area(page).fill(draft);
  await expect(area(page)).toHaveValue(draft);
  await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    shell.platform = "desktop";
    shell.save = async (_, files) => {
      window.sent = files;
      return { changed: ["top.sp"] };
    };
    void (await import("./editor.js")).save();
  });
  await page.locator("dialog[open]").getByRole("button", { name: "Cancel" }).click();
  await expect(area(page)).toHaveValue(draft);
  const { sent, dirty } = await page.evaluate(async () => ({ sent: window.sent[0], dirty: (await import("./edits.js")).dirty()[0] }));
  expect(sent.text).toContain(pin);
  expect(dirty.text).toBe(edited);
  expect(dirty.read).toBe(main.replaceAll("\r\n", "\n"));
  expect(dirty.text).toBe(sent.before);
  expect(dirty.read).toBe(sent.read);
});

test("a cancelled Save As prepares a copy without altering the source", async ({ page }) => {
  await open(page);
  const result = await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    let copy;
    shell.saveAs = async (_, file) => { copy = file; return null; };
    await (await import("./editor.js")).saveAs();
    return { copy, original: window.viewer.doc.files[0].text, edits: window.viewer.edits };
  });
  expect(result.copy.text).toContain(pin);
  expect(result.original).toBe(main);
  expect(result.edits).toMatchObject({ unsaved: [], unapplied: [] });
});

test("Save As from pasted text has a single entry even without a disk snapshot", async ({ page }) => {
  await open(page);
  const copy = await page.evaluate(async () => {
    const { openSource } = await import("./open.js");
    await openSource({ name: "clipboard.sp", temporary: true, text: "* pasted title" }, false);
    return (await import("./editor.js")).prepareSaveFromHost(null, [], { saveAs: true });
  });
  expect(copy).toHaveLength(1);
  expect(copy[0].before).toBe("* pasted title");
  expect(copy[0].text).toContain(pin);
  expect(copy[0].text.endsWith("\n")).toBe(false);
});

test("saving a plain text entry never writes a netlist header", async ({ page }) => {
  const text = "module cell(); endmodule\n";
  await open(page, text, [], "cell.va");
  expect(await download(page)).toBe(text);
});

test("a draft's new and replaced includes decide the package before and after Apply", async ({ page }) => {
  const original = "* top\nR1 a 0 1k\n.end\n";
  const draft = original.replace("R1", '.include "next.inc"\nR1');
  const child = ref => '* part\n* @RNL(type="header") { @VERSION("0.4"); ' + ref + ' }\n';
  const off = child('@USE-PACKAGE(name="rnl-std-all") {}');
  for (const [before, next] of [[original, off], [draft.replace("next", "old"), child(pin)], [original, '.include "off.inc"\n']]) {
    const extra = [["old.inc", "* old\n"], ["next.inc", next], ["off.inc", off]];
    await open(page, before, extra);
    await command(page, "toggle-edit");
    await area(page).fill(draft);
    const copy = await page.evaluate(async () => {
      const { prepareSaveFromHost } = await import("./editor.js");
      const { currentSource } = await import("./open.js");
      return prepareSaveFromHost(currentSource().path, [], { saveAs: true });
    });
    const direct = await download(page);
    await open(page, before, extra);
    await command(page, "toggle-edit");
    await area(page).fill(draft);
    await command(page, "toggle-edit");
    await expect(area(page)).toBeHidden();
    await page.waitForFunction(() => !document.body.classList.contains("busy"));
    const applied = await download(page);
    expect([copy[0].text, direct, applied]).toEqual([draft, draft, draft]);
  }
});

test("a download uses the unapplied child draft without saving that child", async ({ page }) => {
  const top = '* top\n.include "part.inc"\n.end\n';
  await open(page, top, [["part.inc", "* old\n"], ["off.inc", '* off\n* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-all") {} }\n']]);
  const child = await page.evaluate(async () => {
    const { setText } = await import("./edits.js");
    const path = window.viewer.doc.files[1].path;
    setText(path, '* draft\n.include "off.inc"\n');
    return path;
  });
  expect(await download(page)).toBe(top);
  expect(await page.evaluate(() => window.viewer.edits.unsaved)).toEqual([child]);
});

test("a top-level include can supply or disable the package without changing either file", async ({ page }) => {
  const top = '* top\n.include "part.inc"\n.end\n';
  for (const ref of [pin, '@USE-PACKAGE(name="rnl-std-all") {}']) {
    const child = '* part\n* @RNL(type="header") { @VERSION("0.4"); ' + ref + ' }\nR1 a 0 1k\n';
    await open(page, top, [["part.inc", child]]);
    expect(await download(page)).toBe(top);
    await page.evaluate(async () => (await import("./text.js")).showFile(1));
    expect(await download(page)).toBe(child);
  }
});

// Hold the actual rebuild after the browser has received the download. A second
// command must not prepare against the old document or lose the user's open.
for (const next of ["save", "open"]) {
  test("post-save rebuild finishes before another " + next, async ({ page }) => {
    await open(page);
    await page.evaluate(async () => {
      const { shell } = await import("./shell.js");
      const { isLoading } = await import("./open.js");
      const reader = shell.reader;
      const prepare = shell.prepareSave;
      window.started = new Promise(resolve => {
        const hold = new Promise(release => { window.release = release; });
        shell.reader = async (...args) => {
          if (!args[2]?.background) {
            shell.reader = reader;
            resolve();
            await hold;
          }
          return reader.apply(shell, args);
        };
      });
      window.preparing = [];
      shell.prepareSave = (...args) => {
        window.preparing.push(isLoading());
        return prepare.apply(shell, args);
      };
    });
    const saved = await download(page);
    expect(saved).toContain(pin);
    await page.evaluate(() => window.started);
    if (next === "save") {
      const second = page.waitForEvent("download");
      await page.keyboard.press("Control+s");
      await page.evaluate(() => window.release());
      expect(fs.readFileSync(await (await second).path(), "utf8")).toBe(saved);
      expect(await page.evaluate(() => window.preparing)).toEqual([false, false]);
    } else {
      const opened = await page.evaluate(async () => {
        const { openSource } = await import("./open.js");
        const opening = openSource({ name: "other.sp", text: "* Other\nR2 b 0 99k\n.end\n" }, false);
        window.release();
        await opening;
        return window.viewer.doc.files[0].text;
      });
      expect(opened).toContain("R2 b 0 99k");
    }
    await expect(page.locator("dialog[open]")).toHaveCount(0);
  });
}
