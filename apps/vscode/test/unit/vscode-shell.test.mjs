import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import { test } from "node:test";

test("revert stays pending if the page becomes busy while loading its handlers", { timeout: 5000 }, async () => {
  const url = new URL("../../../viewer-ui/shells/vscode.js", import.meta.url).href;
  const mock = {
    loading: false, reverts: 0, imported: Promise.withResolvers(), release: Promise.withResolvers(), versions: [],
  };
  const modules = {
    "./machine.js": 'export async function machineShell({ api }) { return { fileChanges: () => api("api/changes") }; }',
    "./web.js": "export const useHostDrop = () => {};",
    "../dialog.js": "export const modal = () => false;",
    "../open.js": "export const isLoading = () => globalThis.revertTest.loading;",
    "../editor.js": `
      const mock = globalThis.revertTest;
      mock.imported.resolve();
      await mock.release.promise;
      export async function revertFromHost() { mock.reverts++; }
    `,
  };
  const hooks = registerHooks({
    resolve(specifier, context, next) {
      if (context.parentURL === url && Object.hasOwn(modules, specifier)) {
        return { url: "data:text/javascript," + encodeURIComponent(modules[specifier]), shortCircuit: true };
      }
      return next(specifier, context);
    },
  });
  globalThis.revertTest = mock;
  globalThis.window = new EventTarget();
  globalThis.document = new EventTarget();
  globalThis.acquireVsCodeApi = () => ({
    postMessage({ id, documentVersion }) {
      mock.versions.push(documentVersion);
      const documentUpdates = documentVersion === 0 ? [{ version: 1, revert: true }] : [];
      queueMicrotask(() => window.dispatchEvent(new MessageEvent("message", {
        data: { rnl: 1, id, value: { documentUpdates } },
      })));
    },
  });
  try {
    const { default: shell } = await import(url);
    const first = shell.fileChanges(0);
    await mock.imported.promise;
    mock.loading = true;
    mock.release.resolve();
    await first;
    assert.equal(mock.reverts, 0);

    mock.loading = false;
    await shell.fileChanges(0);
    await shell.fileChanges(0);
    assert.equal(mock.reverts, 1);
    assert.deepEqual(mock.versions, [0, 0, 1]);
  } finally {
    hooks.deregister();
    delete globalThis.acquireVsCodeApi;
    delete globalThis.window;
    delete globalThis.document;
    delete globalThis.revertTest;
  }
});
