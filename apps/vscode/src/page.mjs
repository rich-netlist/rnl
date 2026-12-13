// The page of a webview: the web viewer's own (apps/web's build, bundled into the extension), its index.html given to the
// webview with what a webview needs. Its files are the extension's resources, served from another origin than the
// webview's document, so the page is told where they are (`<base>`), the bundles of its Workers made for that
// (apps/viewer-ui/shells/worker-sources.js), and a content security policy that lets it run its own scripts, each with
// the nonce of this page, its WebAssembly and its Workers from blobs, and nothing else: the page asks no server.

/** What a webview of the extension may load and run, `cspSource` its resources' origin. */
export function contentPolicy(cspSource, nonce) {
  return [
    "default-src 'none'",
    `script-src ${cspSource} 'nonce-${nonce}' 'wasm-unsafe-eval'`,
    // (a Worker started from a blob has the page's policy: it fetches its WebAssembly from a blob too)
    `worker-src ${cspSource} blob:`,
    `connect-src ${cspSource} blob:`,
    `style-src ${cspSource} 'unsafe-inline'`,
    `img-src ${cspSource} data: blob:`,
    `font-src ${cspSource}`,
  ].join("; ");
}

/** The bundles of the page's Workers, by the paths the extension's build gives them (build.mjs). */
export const WORKERS = {
  core: { module: "core/worker.bundle.js", wasm: "core/rnl_runtime_wasm.wasm" },
  solver: { module: "solver-worker.bundle.js", wasm: "core/rnl_solver_wasm.wasm" },
};

const attribute = (text) => text.replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/</g, "&lt;").replace(/>/g, "&gt;");

/**
 * What a page under the extension's tests tells its host, and nothing else does (extension.mjs, in VS Code's test mode
 * only): what it shows, each time that changes, and the errors and refusals of its policy it meets, as messages
 * `{ rnl: 1, probe }`; it runs a command the test sends, `{ rnl: 1, probe: "command", command }`, as its menu does.
 */
export const PROBE = `(() => {
  // (VS Code's API is acquired once in a page: the probe acquires it first, and gives the shell the same)
  const vscode = acquireVsCodeApi();
  window.acquireVsCodeApi = () => vscode;
  const errors = [];
  let builds = 0;
  let commentResult = null;
  let commentTarget = null;
  window.addEventListener("open-finished", () => builds++);
  const commentModule = () => import(new URL("comment-files.js", document.baseURI).href);
  window.addEventListener("comment-target-changed", () => {
    void commentModule().then((module) => { commentTarget = module.commentTarget(); });
  });
  let last = "";
  const tell = () => {
    const doc = window.viewer?.doc;
    const state = {
      started: window.viewer !== undefined,
      doc: doc ? { path: doc.path ?? null, levels: doc.levels?.length ?? 0, objects: doc.objects?.length ?? 0 } : null,
      busy: document.body.classList.contains("busy"),
      builds,
      preview: document.body.classList.contains("preview") && !document.body.classList.contains("solving"),
      minimal: document.getElementById("app")?.classList.contains("minimal") ?? false,
      drawn: document.querySelectorAll("#canvas > svg").length,
      dirty: document.getElementById("netlist-file")?.dataset.unsaved === "true",
      includeStd: document.getElementById("include-std")?.checked,
      autoInclude: document.getElementById("auto-include")?.checked,
      empty: document.getElementById("empty")?.textContent ?? "",
      note: document.getElementById("note")?.textContent ?? "",
      commentBar: document.getElementById("comment-bar")?.textContent ?? "",
      comments: (doc?.levels ?? []).flatMap((level) => (level.comments ?? []).map((c) => ({ id: c.id, text: c.text }))),
      commentResult,
      commentTarget,
      dialog: (document.querySelector("dialog[open]")?.textContent ?? "").slice(0, 400),
      language: document.documentElement.lang,
      errors: errors.slice(),
    };
    const text = JSON.stringify(state);
    if (text !== last) {
      last = text;
      vscode.postMessage({ rnl: 1, probe: state });
    }
  };
  window.addEventListener("error", (e) => errors.push(String(e.message)));
  window.addEventListener("unhandledrejection", (e) => errors.push(String(e.reason?.message ?? e.reason)));
  document.addEventListener("securitypolicyviolation", (e) => errors.push("policy: " + e.violatedDirective + " " + e.blockedURI));
  window.addEventListener("message", (e) => {
    if (e.data?.rnl === 1 && e.data.probe === "command") window.viewer?.command(e.data.command);
    if (e.data?.rnl === 1 && e.data.probe === "open-bundled") {
      document.querySelector(".lib-group[data-group=public] .pool-open")?.dispatchEvent(new MouseEvent("click", { bubbles: true, shiftKey: e.data.shiftKey }));
    }
    if (e.data?.rnl === 1 && e.data.probe === "accept-dialog") {
      const buttons = [...document.querySelectorAll("dialog[open] .dialog-buttons button")];
      buttons.find((button) => e.data.label ? button.textContent === e.data.label : button.classList.contains("default"))?.click();
    }
    if (e.data?.rnl === 1 && e.data.probe === "comment") {
      const { action, request } = e.data;
      void commentModule().then(async ({ chooseCommentTarget, writeComment }) => {
        if (action === "open") document.querySelector("#comment-bar button")?.click();
        if (action === "choose-target") await chooseCommentTarget();
        if (action === "use-netlist") {
          [...document.querySelectorAll('dialog[open] [role="option"]')]
            .find((option) => option.textContent.startsWith("This netlist,"))?.click();
          [...document.querySelectorAll("dialog[open] .dialog-buttons button")]
            .find((button) => button.textContent === "Choose")?.click();
        }
        if (action === "write") commentResult = { value: await writeComment(request) };
      }).catch((error) => { commentResult = { error: error.message }; });
    }
    if (e.data?.rnl === 1 && e.data.probe === "drop") {
      const dataTransfer = new DataTransfer();
      if (e.data.uri) dataTransfer.setData("application/vnd.code.uri-list", e.data.uri);
      else dataTransfer.items.add(new File(["* dropped\\n"], "dropped.sp"));
      document.getElementById("canvas").dispatchEvent(new DragEvent("drop", { bubbles: true, cancelable: true, dataTransfer }));
    }
    if (e.data?.rnl === 1 && e.data.probe === "open-text") {
      void import(new URL("open.js", document.baseURI).href).then(({ openSource }) =>
        openSource({ name: "clipboard.sp", text: e.data.text, temporary: true }));
    }
    if (e.data?.rnl === 1 && e.data.probe === "edit") {
      const area = document.querySelector("#source .editor:not([hidden]) textarea.area");
      if (!area) return;
      area.value = e.data.replace ? e.data.text : e.data.text + area.value;
      area.dispatchEvent(new Event("input", { bubbles: true }));
    }
  });
  setInterval(tell, 200);
})();`;

/**
 * The page's index.html as the webview shows it: with its base, `base` the address of the page's folder among the
 * webview's resources (ending in "/"), its policy, where its Workers' bundles are (`workers`: those of `WORKERS` that the
 * build has), and the nonce on each of its scripts; with `probe`, what a page under the tests tells (`PROBE`).
 */
export function pageHtml(index, { base, cspSource, nonce, workers, probe = false }) {
  const head = /<meta charset="utf-8">\n?/i;
  if (!head.test(index)) throw new Error("the page has no <meta charset> to put the webview's own after");
  const scripts = index.match(/<script(?=[\s>])/g)?.length ?? 0;
  if (scripts === 0) throw new Error("the page has no script");
  const added = [
    '<meta charset="utf-8">',
    `<meta http-equiv="Content-Security-Policy" content="${attribute(contentPolicy(cspSource, nonce))}">`,
    `<base href="${attribute(base)}">`,
    `<meta name="rnl-workers" content="${attribute(JSON.stringify(workers))}">`,
    "",
  ].join("\n");
  let html = index.replace(head, added);
  // (first in the body, before the page's own scripts)
  if (probe) html = html.replace(/<body([^>]*)>/i, (body) => `${body}
<script>${PROBE}</script>`);
  return html.replace(/<script(?=[\s>])/g, `<script nonce="${nonce}"`);
}
