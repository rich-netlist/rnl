// The real desktop shell, with only the Tauri bridge mocked: what it hands `invoke` as its third argument, the options.
// write_project_file (Open Project) reads the file's path within the project's folder from a header, and save_image
// (Export Image) its default name and its kind; an `invoke` that drops the options, as the shell's once did, leaves the
// first without a path and makes Export PNG offer drawing.svg. write_project_archive (Save Project) takes no path: the app
// writes where its own dialog was answered.
import { expect, test } from "../viewer.js";

/** Mock the bridge, and call the real shell with `body`, which gets it as `desktop` and returns what it likes; give the calls. */
async function calls(page, viewer, answers, body) {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  return page.evaluate(async ({ answers, body }) => {
    const recorded = [];
    window.__TAURI__ = {
      event: { listen: async () => () => {} },
      core: {
        invoke: async (command, args, options) => {
          recorded.push({ command, args: args instanceof Uint8Array ? { bytes: args.length } : (args ?? null), options: options ?? null });
          return answers[command];
        },
      },
      webview: { getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }) },
    };
    const desktop = (await import("../shells/desktop.js")).default;
    await new Function("desktop", `return (${body})(desktop)`)(desktop);
    return recorded.filter((c) => ["write_project_archive", "write_project_file", "save_image", "pick_project_save", "export_svg", "comment_summary", "file_texts"].includes(c.command));
  }, { answers, body: body.toString() });
}

test("Export Image gives save_image the image's name and kind as headers", async ({ page, viewer }) => {
  const recorded = await calls(page, viewer, {}, async (desktop) => { await desktop.saveImage("amp 1.png", new Blob(["abc"]), "png"); });
  expect(recorded).toEqual([{ command: "save_image", args: { bytes: 3 }, options: { headers: { name: "amp%201.png", kind: "png" } } }]);
});

test("Export Image tells export_svg whether the document shown is a solve's preview and forwards comment and preview options", async ({ page, viewer }) => {
  const comments = { status: "open", hidden_layers: ["blue"], dark: true, paper: "#18181c", recolor_base: false };
  const previewFiles = { "amp.sp": "* solved with new comment\n.end\n" };
  const recorded = await calls(page, viewer, { export_svg: "<svg/>" }, async (desktop) => {
    const request = { level: 0, title: "amp", overlays: {}, source: { path: "C:/w/amp.sp", view: "sub.inc" }, edits: null };
    await desktop.exportSvg({ ...request, preview: true, previewFile: null });
    await desktop.exportSvg({ ...request, preview: true, previewFile: "sub.inc", previewFiles: { "amp.sp": "* solved with new comment\n.end\n" } });
    await desktop.exportSvg(request);
    await desktop.exportSvg({
      ...request,
      comments: { status: "open", hidden_layers: ["blue"], dark: true, paper: "#18181c", recolor_base: false },
    });
  });
  expect(recorded.map((c) => [c.command, c.args.preview, c.args.path, c.args.file, c.args.previewFiles ?? null, c.args.comments ?? null])).toEqual([
    ["export_svg", true, "C:/w/amp.sp", null, null, null],
    ["export_svg", true, "C:/w/amp.sp", "sub.inc", previewFiles, null],
    ["export_svg", false, "C:/w/amp.sp", "sub.inc", null, null],
    ["export_svg", false, "C:/w/amp.sp", "sub.inc", null, comments],
  ]);
});

test("Desktop commentSummary splits SummaryOptions from Filter, preserves subcircuit and preview scopes, and isolates remote sources", async ({ page, viewer }) => {
  const recorded = await calls(page, viewer, {
    reading_core: { version: "0.7.0", format: 3 },
    solve_preview: { document: { file: null, levels: [{ title: "top.sp", host: 0 }] }, report: {} },
    comment_summary: [],
  }, async (desktop) => {
    // 1. Reader-backed non-entry included file: preserves read.file ("sub.inc") and splits with_marks/with_context out of filter.
    const localSrc = { path: "C:/w/top.sp" };
    const reader = await desktop.reader(localSrc, { "sub.inc": "* edited\n" });
    const subDoc = { file: "sub.inc", files: [{ path: "top.sp" }, { path: "sub.inc" }], levels: [{ title: "sub", host: 1 }] };
    reader.finish(subDoc);
    await desktop.commentSummary(subDoc, { level: "sub", host: 1 }, false);
    await desktop.commentSummary(subDoc, { level: "sub", host: 1, with_marks: true, with_context: true }, false);

    // 2. Whole-document Solve All preview: preserves file=null from solve_preview document and preview=true.
    const solved = await desktop.solve(localSrc, { config: "", level: null }, { "top.sp": "* edit\n" });
    await desktop.commentSummary(solved.document, { level: "sub", host: 1, with_context: true }, true);

    // 3. Remote isolated source: keeps remote=true, empty pool, and null unit.
    const remoteSrc = { path: "/remote/top.sp", remote: true, isolated: true, trust: "remote", buildContext: { files: { "/remote/top.sp": "* r\n.end\n" } } };
    const remoteReader = await desktop.reader(remoteSrc, null);
    const remoteDoc = { file: "top.sp", files: [{ path: "top.sp" }], levels: [{ title: "top.sp", host: 0 }] };
    remoteReader.finish(remoteDoc);
    await desktop.commentSummary(remoteDoc, { level: "top.sp", host: 0, with_marks: true }, false);
  });
  expect(recorded.map((c) => ({
    command: c.command,
    path: c.args.path,
    file: c.args.file,
    preview: c.args.preview,
    edits: c.args.edits,
    filter: c.args.filter,
    options: c.args.options ?? null,
    remote: c.args.remote ?? false,
    pool: c.args.pool,
    unit: c.args.unit,
  }))).toEqual([
    {
      command: "comment_summary",
      path: "C:/w/top.sp",
      file: "sub.inc",
      preview: false,
      edits: { "sub.inc": "* edited\n" },
      filter: { level: "sub", host: 1 },
      options: null,
      remote: false,
      pool: [],
      unit: null,
    },
    {
      command: "comment_summary",
      path: "C:/w/top.sp",
      file: "sub.inc",
      preview: false,
      edits: { "sub.inc": "* edited\n" },
      filter: { level: "sub", host: 1 },
      options: { with_marks: true, with_context: true },
      remote: false,
      pool: [],
      unit: null,
    },
    {
      command: "comment_summary",
      path: "C:/w/top.sp",
      file: null,
      preview: true,
      edits: { "top.sp": "* edit\n" },
      filter: { level: "sub", host: 1 },
      options: { with_context: true },
      remote: false,
      pool: [],
      unit: null,
    },
    {
      command: "comment_summary",
      path: "/remote/top.sp",
      file: "top.sp",
      preview: false,
      edits: null,
      filter: { level: "top.sp", host: 0 },
      options: { with_marks: true },
      remote: true,
      pool: [],
      unit: null,
    },
  ]);
});

test("Desktop commentSummary hydrates unloaded shown.files via file_texts and pins displayed texts without overriding explicit edits or solve outputs", async ({ page, viewer }) => {
  const recorded = await calls(page, viewer, {
    reading_core: { version: "0.7.0", format: 3 },
    file_texts: ["* top from KeptTexts\n.include sub.inc\n.end\n", ""],
    solve_preview: {
      document: {
        file: "sub.inc",
        files: [
          { path: "top.sp", text: "" },
          { path: "sub.inc", text: "* solved sub\n" },
        ],
        levels: [{ title: "sub", host: 1 }],
      },
      report: {},
    },
    comment_summary: [],
  }, async (desktop) => {
    // 1. Non-preview: hydrates empty top.sp and genuinely empty.inc via file_texts once, pins both, and keeps explicit unsaved edit for sub.inc higher priority.
    const localSrc = { path: "C:/w/top.sp" };
    const reader = await desktop.reader(localSrc, { "sub.inc": "* unsaved sub edit\n" });
    const subDoc = {
      file: "sub.inc",
      files: [
        { path: "top.sp", text: "" },
        { path: "empty.inc", text: "" },
        { path: "sub.inc", text: "* older sub text\n" },
        { path: "<bundled>/0.4/rnl-std-all.rnl", text: "* std\n" },
      ],
      levels: [{ title: "sub", host: 1 }],
    };
    reader.finish(subDoc);
    await desktop.commentSummary(subDoc, { level: "sub", host: 1, with_context: true }, false);
    // A second call must not invoke file_texts again even though empty.inc is still "".
    await desktop.commentSummary(subDoc, { level: "sub", host: 1, with_marks: true }, false);

    // 2. Preview: does not pin an unhydrated empty non-active file ("top.sp") as "" and keeps explicit pre-solve edits beneath solves.written().
    const solved = await desktop.solve(localSrc, { config: "", level: "sub" }, { "top.sp": "* pre-solve top\n" });
    await desktop.commentSummary(solved.document, { level: "sub", host: 1, with_marks: true }, true);
  });

  expect(recorded.map((c) => c.command)).toEqual(["file_texts", "comment_summary", "comment_summary", "comment_summary"]);
  expect(recorded[0].args.paths).toEqual(["top.sp", "empty.inc"]);
  expect(recorded[1].args).toMatchObject({
    path: "C:/w/top.sp",
    file: "sub.inc",
    preview: false,
    edits: {
      "top.sp": "* top from KeptTexts\n.include sub.inc\n.end\n",
      "empty.inc": "",
      "sub.inc": "* unsaved sub edit\n",
    },
    filter: { level: "sub", host: 1 },
    options: { with_context: true },
  });
  expect(recorded[1].args.edits).not.toHaveProperty("<bundled>/0.4/rnl-std-all.rnl");
  expect(recorded[2].args).toMatchObject({
    path: "C:/w/top.sp",
    file: "sub.inc",
    preview: false,
    edits: {
      "top.sp": "* top from KeptTexts\n.include sub.inc\n.end\n",
      "empty.inc": "",
      "sub.inc": "* unsaved sub edit\n",
    },
    filter: { level: "sub", host: 1 },
    options: { with_marks: true },
  });
  expect(recorded[3].args).toMatchObject({
    path: "C:/w/top.sp",
    file: "sub.inc",
    preview: true,
    edits: {
      "top.sp": "* pre-solve top\n",
      "sub.inc": "* solved sub\n",
    },
    filter: { level: "sub", host: 1 },
    options: { with_marks: true },
  });
});

test("Save Project writes the archive with no path of its own, where the dialog was answered, and offers it next time", async ({ page, viewer }) => {
  const recorded = await calls(page, viewer, { pick_project_save: "C:/p/a b.zip" }, async (desktop) => {
    await desktop.saveProject("a", async () => new Blob(["12345"]));
    await desktop.saveProject("a", async () => new Blob(["123"]));
  });
  expect(recorded).toEqual([
    { command: "pick_project_save", args: { name: "a", last: null }, options: null },
    { command: "write_project_archive", args: { bytes: 5 }, options: null },
    { command: "pick_project_save", args: { name: "a", last: "C:/p/a b.zip" }, options: null },
    { command: "write_project_archive", args: { bytes: 3 }, options: null },
  ]);
});

test("Save Project writes nothing when its dialog is cancelled", async ({ page, viewer }) => {
  const recorded = await calls(page, viewer, { pick_project_save: null }, async (desktop) => {
    await desktop.saveProject("a", async () => new Blob(["12345"]));
  });
  expect(recorded).toEqual([{ command: "pick_project_save", args: { name: "a", last: null }, options: null }]);
});

test("Open Project writes each file of the project with its path within the chosen folder as a header", async ({ page, viewer }) => {
  const answers = { pick_project_folder: "C:\\p\\", existing_files: [] };
  const recorded = await calls(page, viewer, answers, async (desktop) => {
    const bytes = { "C:/p/1-first/a.sp": new Uint8Array([1, 2]), "C:/p/2-second/b c.sp": new Uint8Array([3]) };
    await desktop.projectRoot({ path: "C:/p.zip" }, { files: [{ path: "1-first/a.sp" }, { path: "2-second/b c.sp" }] });
    await desktop.projectSource({ bytes, entry: "C:/p/1-first/a.sp", pool: Object.keys(bytes) }, { path: "C:/p.zip" });
  });
  expect(recorded).toEqual([
    { command: "write_project_file", args: { bytes: 2 }, options: { headers: { path: "1-first%2Fa.sp" } } },
    { command: "write_project_file", args: { bytes: 1 }, options: { headers: { path: "2-second%2Fb%20c.sp" } } },
  ]);
});

test("Open Project writes no file outside the chosen folder, nor any before a folder is chosen", async ({ page, viewer }) => {
  const answers = { pick_project_folder: "C:/p", existing_files: [] };
  const recorded = await calls(page, viewer, answers, async (desktop) => {
    const outside = { bytes: { "C:/q/a.sp": new Uint8Array([1]) }, entry: "C:/q/a.sp", pool: [] };
    const failures = [];
    try { await desktop.projectSource(outside, { path: "C:/p.zip" }); } catch (e) { failures.push(e.message); }
    await desktop.projectRoot({ path: "C:/p.zip" }, { files: [{ path: "a.sp" }] });
    // a name that only begins as the folder's does is not in it
    const beside = { bytes: { "C:/pq/a.sp": new Uint8Array([1]) }, entry: "C:/pq/a.sp", pool: [] };
    try { await desktop.projectSource(beside, { path: "C:/p.zip" }); } catch (e) { failures.push(e.message); }
    if (failures.length !== 2) throw new Error(`refused ${failures.length} of 2: ${failures.join("; ")}`);
  });
  expect(recorded).toEqual([]);
});

test("the desktop listens for agent requests and keeps a notification received during an empty take", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  const result = await page.evaluate(async () => {
    let notify, enable = false, took = 0, removed = 0, answer;
    const calls = [];
    window.__TAURI__ = {
      event: { listen: async (name, handler) => {
        calls.push(name);
        notify = handler;
        return () => { removed++; };
      } },
      core: { invoke: async (command, args) => {
        calls.push(command);
        if (command === "control_start") return enable;
        if (command === "control_next") {
          if (took++ === 0) {
            notify();
            return null;
          }
          return { id: 1, request: { state: true } };
        }
        if (command === "control_done") answer = args;
      } },
    };
    const desktop = (await import("../shells/desktop.js")).default;
    const off = await desktop.controlStart();
    enable = true;
    const on = await desktop.controlStart();
    const next = await desktop.controlNext();
    await desktop.controlDone(next.id, { ok: true, result: null });
    return { off, on, removed, calls, next, answer };
  });
  expect(result).toEqual({
    off: false, on: true, removed: 1,
    calls: ["agent-control-queued", "control_start", "agent-control-queued", "control_start", "control_next", "control_next", "control_done"],
    next: { id: 1, request: { state: true } },
    answer: { id: 1, answer: { ok: true, result: null } },
  });
});

test("an agent export uses the checked path and replaces a file only when asked", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  const result = await page.evaluate(async () => {
    const calls = [];
    const path = "C:/project/diagram 1.svg";
    window.__TAURI__ = { core: { invoke: async (command, args, options) => {
      calls.push({ command, args, options });
      if (command === "agent_path") return path;
      if (command === "agent_write") return options.headers.overwrite === "1" ? { path } : { exists: path };
    } } };
    const desktop = (await import("../shells/desktop.js")).default;
    const checked = await desktop.agentPath("C:/project/./diagram 1.svg", "write");
    const image = new Blob(["<svg/>"]);
    desktop.agentChoose(checked, false);
    const refused = await desktop.saveImage("diagram.svg", image, "svg");
    const first = desktop.agentChosen();
    desktop.agentChoose(checked, true);
    const written = await desktop.saveImage("diagram.svg", image, "svg");
    const second = desktop.agentChosen();
    await desktop.saveImage("diagram.svg", image, "svg");
    return { refused, first, written, second, calls: calls.map(({ command, args, options }) =>
      command === "agent_path" ? [command, args] : [command, options.headers]) };
  });
  const path = "C:/project/diagram 1.svg";
  const encoded = encodeURIComponent(path);
  expect(result).toEqual({
    refused: null, first: { used: true, exists: path },
    written: path, second: { used: true, exists: null },
    calls: [
      ["agent_path", { path: "C:/project/./diagram 1.svg", kind: "write" }],
      ["agent_write", { path: encoded, overwrite: "0" }],
      ["agent_write", { path: encoded, overwrite: "0" }],
      ["agent_write", { path: encoded, overwrite: "1" }],
      ["save_image", { name: "diagram.svg", kind: "svg" }],
    ],
  });
});
