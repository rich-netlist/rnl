# RNL Viewer for VS Code

The RNL Viewer in an editor of VS Code: it draws the schematic that RNL records keep in a SPICE or Spectre netlist, beside the netlist's text, and draws it again as soon as the file changes on disk, as when an agent writes it. It is the desktop viewer's page, with the files of the workspace behind it, and it works in VS Code and in the editors built on it, such as Cursor, and where the agents' VS Code extensions run.

## Open a netlist in the viewer

The viewer is offered for the files every RNL viewer lists: `.sp`, `.spi`, `.spice`, `.cir`, `.ckt`, `.net`, `.netlist`, `.inc`, `.lib`, `.scs` and `.rnl` (the core's formats; [`formats.mjs`](formats.mjs) checks that the list is theirs). It never takes the place of the text editor unless you say so:

- **RNL: Open in Viewer** and **RNL: Open in Viewer to the Side**, in the Command Palette, open the file of the editor shown; in the Explorer's menu of a file, **Open in Viewer** opens that file.
- The button in the title of a netlist's text editor opens the viewer beside it.
- **Reopen Editor With…** and **Open With…** offer **RNL Viewer**.
- To open such files in the viewer by default, name it in your settings:

  ```json
  "workbench.editorAssociations": { "*.sp": "rnl.viewer", "*.scs": "rnl.viewer" }
  ```

A file that changes on disk is read again and drawn at once (**`rnl.reloadOnChange`**, on by default). When it is off, the viewer's own choice applies: **File › Reload Changed Files Automatically**, or else a note that the file changed.

## What it reads

The extension reads the files for the viewer as the local viewer does ([`crates/rnl-viewer-serve`](../../crates/rnl-viewer-serve/src/files.rs)), and nothing else:

- the folders of the workspace;
- the folder of the file opened, and the one above it, unless that one is your home folder, holds it, or is the root;
- a single file of a folder too broad to give whole.

Nothing hidden (a name that starts with a dot) below those folders is read, a link that leads out of them does not count, and a file larger than 256 MiB is not read. The viewer's page asks no server: its policy lets it reach only the extension's own files.

The interface is in the language VS Code is shown in, until you choose another in the viewer. Its settings (the View menu's choices and the others) are kept in a file of the extension's own, in the folder VS Code gives it.

## What differs from the desktop viewer

- The core and the solver run in the page as WebAssembly, as on the web.
- The menus and dialogs are the page's own; the keys VS Code keeps for itself do not reach the page.
- Only a workspace of files on a disk is supported, on this computer or a remote one (Remote SSH, WSL, Dev Containers): not a virtual one, such as vscode.dev's.

## Build and test

The extension is built from the web viewer's build (`node apps/web/build.mjs`, which needs Rust with the `wasm32-unknown-unknown` target):

```sh
cd apps/vscode
npm ci
node build.mjs                 # the web viewer, with its solver, then the extension, in dist/
node build.mjs --package       # and its .vsix, rnl-viewer-VERSION.vsix
npm test                       # the host's rules and answers, and package.json
node test/run.mjs              # the extension in VS Code (RNL_VSCODE_VERSION or RNL_VSCODE_EXE)
```

`build.mjs` copies the page into `dist/page/` and bundles each of its Workers into one module, with its WebAssembly's address left for the page to fill in: a webview serves the extension's files from another origin than its page, where a module Worker cannot start from them, so the page starts each Worker from a blob ([`shells/worker-sources.js`](../viewer-ui/shells/worker-sources.js)). The host, [`src/extension.mjs`](src/extension.mjs) and what it imports, is bundled into `dist/extension.js`.

| File | What it is |
| --- | --- |
| `src/extension.mjs` | The custom editor `rnl.viewer` and the commands; a webview for each file opened, its page given by `page.mjs`, its messages answered by `host.mjs`. |
| `src/page.mjs` | The page's `index.html` as a webview shows it: its base, its content security policy, its Workers' bundles and the nonce of its scripts. |
| `src/host.mjs` | What the host answers the page ([`shells/vscode.js`](../viewer-ui/shells/vscode.js)): the routes of the local program's API, and a file of the machine read by its path. |
| `src/roots.mjs` | The folders the page may read, by the local program's rules. |
| `src/changes.mjs` | The files the page read that changed on disk, looked at each time the page asks, once a second. |
| `src/settings.mjs` | The viewer's settings, in a file of the extension's own, written under a lock. |
| `src/paths.mjs` | Paths as the page names them. |
| `formats.mjs` | The files offered the viewer, from the core's formats, in `package.json`. |
| `test/unit/` | The host's rules and answers, and `package.json`, without VS Code. |
| `test/run.mjs`, `test/suite/` | The extension in VS Code: started on a workspace of its own, its pages tell what they show (in VS Code's test mode only). |
