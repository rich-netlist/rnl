// The VS Code shell: the page in a webview of the VS Code extension (apps/vscode), an editor of VS Code that shows a
// netlist of the workspace. It is the shell of a machine's files (shells/machine.js), the desktop viewer: the files are
// those of the machine the extension's host runs on (this computer, or a remote one, WSL or a container, as VS Code
// reaches it), which the host reads and writes for the page with VS Code's file system, under the local program's rules
// (crates/rnl-viewer-serve). The page asks the host with messages (`postMessage`), each with an id that its answer
// has too; bytes go as an ArrayBuffer. The host answers the routes of the local program's API, and reads a file of the
// machine by its path, as the page names it (`/C:/x/y` on Windows, the path itself elsewhere).
//
// What differs from the desktop is what a webview cannot do, or VS Code does itself: the menus and dialogs are the
// page's own, but for the choosers of files, which are VS Code's; the core and the solver run in the page as
// WebAssembly, started from blobs (worker-sources.js); the interface is in the language VS Code is shown in, until the
// user chooses another.

import { machineShell } from "./machine.js";

const vscode = acquireVsCodeApi();

// the calls the host has not answered, by id: { resolve, reject }
const waiting = new Map();
let lastId = 0;

window.addEventListener("message", (event) => {
  const answer = event.data;
  if (!answer || answer.rnl !== 1 || typeof answer.id !== "number") return;
  const call = waiting.get(answer.id);
  if (!call) return;
  waiting.delete(answer.id);
  if (typeof answer.error === "string") call.reject(new Error(answer.error));
  else call.resolve(answer.value);
});

/** Ask the host: `kind` and what it takes; resolves to what it answers, rejects with the error it says. */
function ask(kind, request) {
  return new Promise((resolve, reject) => {
    const id = ++lastId;
    waiting.set(id, { resolve, reject });
    vscode.postMessage({ rnl: 1, id, kind, ...request });
  });
}

/** The bytes of a message, as an ArrayBuffer of their own. */
const buffer = (bytes) => (bytes.byteOffset === 0 && bytes.byteLength === bytes.buffer.byteLength ? bytes.buffer : bytes.slice().buffer);

/** The program's API, as the host answers it (machine.js `Machine.api`). */
const api = (route, { method = "GET", body, bytes } = {}) =>
  ask("api", { route, method: bytes !== undefined ? "POST" : method, ...(body !== undefined ? { body } : {}), ...(bytes !== undefined ? { bytes: buffer(bytes) } : {}) });

const folderOf = (path) => path.slice(0, path.lastIndexOf("/")) || "/";

const session = await api("api/session");

/** @type {import("../shell.js").Shell} */
export default {
  ...(await machineShell({
    api,
    file: (path, again) => ask("file", { path, again: again === true }),
    encodeLike: async (path, text) => new Uint8Array(await ask("encode-like", { path, text })),
    // VS Code's own dialogs, which start in `start` and say where the user chose
    async choose({ kind, start, name, title, action, remember }) {
      const chosen = await ask("choose", { kind, start, name: name ?? null, title: title ?? null, action: action ?? null });
      if (!chosen) return null;
      remember(kind === "folder" ? chosen.path : folderOf(chosen.path));
      return chosen;
    },
  })),
  // the interface in the language VS Code is shown in, until the user chooses another
  systemLanguages: session.language ? [session.language] : undefined,
};
