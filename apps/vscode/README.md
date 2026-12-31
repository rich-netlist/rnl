# RNL Viewer for VS Code

The RNL Viewer in an editor of VS Code: it draws the schematic that RNL records keep in a SPICE or Spectre netlist, beside the netlist's text, and draws it again as soon as the file changes on disk, as when an agent writes it. It is the desktop viewer's page, with the files of the workspace behind it, and it works in VS Code and in the editors built on it, such as Cursor, and where the agents' VS Code extensions run.

## Install

Use VS Code 1.90 or later with a local or remote folder on disk. The extension follows the Viewer version. Download `RNL-Viewer-<VERSION>-vscode.vsix` from the matching [Viewer release](https://github.com/rich-netlist/rnl/releases). One VSIX covers all supported platforms and includes the public packages for offline use.

Before installing, compare the SHA-256 digest of the downloaded VSIX with its entry in `SHA256SUMS.txt` from the same Viewer release. The [Viewer release notes](https://github.com/rich-netlist/rnl/tree/main/apps/desktop/release-notes) include extension changes and known limitations.

In VS Code, run **Extensions: Install from VSIX…** from the Command Palette and select the downloaded file. From a terminal, substitute the version in the filename and run:

```sh
code --install-extension "RNL-Viewer-<VERSION>-vscode.vsix"
```

## Open a library

Use **Open in Viewer** on `rnl.lib.json`, `<name>.rnl.lib.json` or the existing `rnl-library.json`. The viewer is optional and the default JSON editor stays the same. If **File › Open File** hides a manifest, switch to **All files**. You can also use **File › Open Library Folder** to scan the top level of its folder for JSON manifests. The viewer recognizes a format 2 library by its contents. Saving a unit edits its netlist and leaves the manifest intact.

## Open a netlist in the viewer

The viewer is offered for the files every RNL viewer lists: `.sp`, `.spi`, `.spice`, `.cir`, `.ckt`, `.net`, `.netlist`, `.inc`, `.lib`, `.scs` and `.rnl` (the core's formats; [`formats.mjs`](https://github.com/rich-netlist/rnl/blob/main/apps/vscode/formats.mjs) checks that the list is theirs). It never takes the place of the text editor unless you say so:

- **RNL: Open in Viewer** and **RNL: Open in Viewer to the Side**, in the Command Palette, open the file of the editor shown; in the Explorer's menu of a file, **Open in Viewer** opens that file.
- The button in the title of a netlist's text editor opens the viewer beside it.
- **Reopen Editor With…** and **Open With…** offer **RNL Viewer**.
- To open such files in the viewer by default, name it in your settings:

  ```json
  "workbench.editorAssociations": { "*.sp": "rnl.viewer", "*.scs": "rnl.viewer" }
  ```

A file that changes on disk is read again and drawn at once (**`rnl.reloadOnChange`**, on by default). When it is off, the viewer's own choice applies: **File › Reload Changed Files Automatically**, or else a note that the file changed.

**File › New Window** opens an independent viewer tab in the same editor group. It carries the current level, selection, Library, and applied edits. The tab keeps that session in memory. **File › Load from Clipboard** previews the text from the VS Code clipboard before opening it. You can also drop a file that VS Code supplies as a file address and that the viewer can already read. For drops that supply a name without a path, use **File › Open File**.

Set **`rnl.startMinimal`** to start new viewer tabs in Minimal Mode. **RNL: Toggle Minimal Mode** changes the current viewer tab. **Full Viewer** on the floating toolbar restores the full interface.

### Open from an agent or another application

Use `vscode://rich-netlist.rnl-viewer/open?file=<encoded absolute path>`. Use the editor's URI scheme in place of `vscode` if it differs. Encode the entire path as one query value. The link opens an existing file to the side. The file must already be readable through the workspace or an open viewer's grants. The link performs no writes. See the [tools reference](https://github.com/rich-netlist/rnl/blob/main/skills/rnl/references/tools.md#the-vs-code-viewer).

### Control the Viewer from an agent

In a trusted workspace, run **RNL: Start Agent Control** from the Command Palette. Control is off by default and starts only for the current extension session. Open a Viewer tab, then open a new integrated terminal. The extension provides the control address in `RNL_VIEWER_CONTROL_URL` and its session token in `RNL_VIEWER_CONTROL`.

```sh
rnl-viewer --control "$RNL_VIEWER_CONTROL_URL" --list
rnl-viewer --control "$RNL_VIEWER_CONTROL_URL" --state
```

`rnl-viewer-local --control` accepts the same arguments. **RNL: Copy Agent Control Address** copies the address and token for an external terminal or agent. In Remote SSH, WSL or a container, the address is loopback on the machine running the extension host. **RNL: Stop Agent Control** closes the listener, removes the terminal environment entries, and invalidates the token. A command already delivered to the Viewer can finish there.

- Extensions can call `rnl.viewer.run(id, args, uri?)`, `rnl.viewer.state(uri?)` or `rnl.viewer.list(uri?)`. Omit the Viewer tab's VS Code URI to use the active Viewer or a visible Viewer beside the active editor. Each command returns the Viewer API's result.
- For a one-way link, use `vscode://rich-netlist.rnl-viewer/run?token=TOKEN&command=ID&args=JSON`. Substitute the editor's URI scheme as needed. Keep `args` last and URI-encode its JSON value. The token is required and the `args` field is optional. The link executes through the same command permissions as other control requests.
- HTTP clients use the [Viewer control protocol](https://github.com/rich-netlist/rnl/blob/main/apps/viewer-ui/README.md#the-agent-api) on `127.0.0.1`. The listener takes at most 10 commands per second, holds up to 16 queued or running requests, and limits request bodies to 1 MiB. A pending request can be queried by ID after 60 seconds. The result is kept for 60 seconds after the command finishes.

Agents use the same permissions as the Viewer command table. Paths must be visible and within existing grants. Supplying a path does not give access to another folder, and replacing a file requires `overwrite: true`.

Viewer 0.7.2 adds `Authorization: Bearer <TOKEN>` and authenticated health checks. Use `X-RNL-Control: <TOKEN>` for compatibility with Viewer 0.7.1. Every supplied credential must match the current session token.

Authenticated `GET /control/health` returns `{"ok":true,"ready":true}` when a Viewer tab can receive commands and `{"ok":true,"ready":false}` otherwise. `HEAD /control/health` returns headers only. Neither check uses a queue slot or counts toward the command rate limit.

From the repository root in a new integrated terminal, use the [panel script](https://github.com/rich-netlist/rnl/blob/main/skills/rnl/scripts/panel.mjs) to control the open Viewer tab. This shell example reads the token from the environment. The session file contains the token, so keep it private and delete it when finished.

```sh
panel=skills/rnl/scripts/panel.mjs
session="$(mktemp -d)/viewer.json"
node "$panel" session save --session-file "$session" --url "$RNL_VIEWER_CONTROL_URL" --token-env RNL_VIEWER_CONTROL --check
node "$panel" session status --session-file "$session"
node "$panel" exec --session-file "$session" state
node "$panel" review --session-file "$session"
node "$panel" sync --session-file "$session"
```

`review` reads comments on the current level. For a control session, `sync` reloads the current file. Only a person can grant network access.

## What it reads

The extension reads the files for the viewer as the local viewer does ([`crates/rnl-viewer-serve`](https://github.com/rich-netlist/rnl/blob/main/crates/rnl-viewer-serve/src/files.rs)), and nothing else:

- the folders of the workspace;
- the folder of the file opened, and the one above it, unless that one is your home folder, holds it, or is the root;
- a single file of a folder too broad to give whole.
- folders chosen with **Include Folder** or **Add Folder to PATH**, and the files and folders named by an opened library manifest.

Nothing hidden (a name that starts with a dot) below those folders is read, a link that leads out of them does not count, and a file larger than 256 MiB is not read. The viewer's page asks no server: its policy lets it reach only the extension's own files.

The interface is in the language VS Code is shown in, until you choose another in the viewer. Its settings (the View menu's choices and the others) are kept in a file of the extension's own, in the folder VS Code gives it.

Set **`rnl.path`** to add search folders from VS Code settings. Absolute paths are accepted. Relative paths start in the workspace folder containing the netlist. Workspace values require workspace trust. The Viewer searches `rnl.path` first, then the folders added to PATH in the Viewer, then the bundled public packages.

## Use the standard package

**File › Use Standard Package** is on by default. The viewer remembers this choice separately from **Auto Include**. **File › New Window** inherits the current tab's choice. Explicit package references and exclusions in the netlist still apply.

Opening a netlist, changing the setting or previewing a solve leaves the files untouched. Applying a solve leaves the edits unsaved. When you save the main netlist, the viewer adds the standard package reference to its header if needed. This also applies to **Save As** and to solved copies that include the main netlist. Saving only an edited include leaves the main file untouched.

## Save edits

Use **File › Save** in the viewer or VS Code's **Save** and **Save All**. Edits to writable files show VS Code's unsaved indicator. Save checks for disk changes before writing and preserves the source encoding and line endings. Use the viewer's UTF-8 save command to convert the encoding. **Save As** uses a native file dialog and saves the top-level netlist. Save any edited includes in place first. For clipboard text or a read-only netlist, use **Save As** to keep the current text and your edits. These edits leave the tab's unsaved indicator off and **Save All** skips them.

**Hard links.** Saving a netlist replaces the file at the saved path. Other hard links keep pointing to the previous file and do not receive the changes. On Linux and macOS, use **Save** in the desktop or local viewer to update all hard links in place.

RNL Viewer writes no recovery backups. Closing a single dirty tab uses VS Code's Save, Don't Save, and Cancel prompt. With hot exit enabled, quitting or reloading with unsaved viewer edits can show VS Code's message that those editors “could not be saved to the backup location.” Choose **OK** to return and save, or **Quit Anyway** or **Reload Anyway** to discard the edits.

## Comments

The viewer finds comment files beside a netlist when they include that netlist. By default, the first comment creates `<netlist>.comment.rnl`. The comment bar lets you open a related file, and **Change…** in the comments panel lets you choose where new comments go. Comment files added on disk appear in the bar. When **Reload Changed Files Automatically** is enabled, the viewer rereads a comment file on disk while you have it open.

For a comment on a read-only or sealed file, choose **Save As** in the **Save Comment Copy** dialog, then select a folder and enter a new file name. The original stays intact.

## Export a schematic or move a project

Use **File → Export Image** to save the schematic as SVG or PNG. **File → Save Project** saves a ZIP containing the netlist, its dependencies and the project's Library files. Before saving, review the selected files, including any clipboard content. You can deselect optional items. Required dependencies stay selected. If the viewer reports a conflict, check the named files and remove any conflicting optional entry before trying again.

**File → Open Project** opens the ZIP after extracting its files to a folder you choose. The viewer asks before replacing existing files. The 256 MiB limit applies to each image, each project ZIP, and the combined size of a project's extracted files.

## Save a solved copy

After **Solve** or **Respace**, use **Solve → Save Solved Copy As** to save the preview. Choose a file for a single-file solve. For a folder copy, the viewer writes the solved files and the dependencies it read under the entry's folder, keeping their relative paths. The copy uses the preview's texts and preserves source encodings. **Save Solved Copy As UTF-8** converts the solved files to UTF-8. The files read by the solve are protected from replacement. A solved copy can hold up to 256 MiB.

## What differs from the desktop viewer

- The core and the solver run in the page as WebAssembly, as on the web.
- The page supplies the viewer menus. The file and folder choosers use VS Code's native dialogs.
- Help opens external links in the system browser. **Check for Updates** opens the release list on GitHub.
- The clipboard and the session handoff for New Window each have a 32 MiB limit.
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

`build.mjs` copies the page into `dist/page/` and bundles each of its Workers into one module, with its WebAssembly's address left for the page to fill in: a webview serves the extension's files from another origin than its page, where a module Worker cannot start from them, so the page starts each Worker from a blob ([`shells/worker-sources.js`](https://github.com/rich-netlist/rnl/blob/main/apps/viewer-ui/shells/worker-sources.js)). The host, [`src/extension.mjs`](https://github.com/rich-netlist/rnl/blob/main/apps/vscode/src/extension.mjs) and what it imports, is bundled into `dist/extension.js`.

| File | What it is |
| --- | --- |
| `src/extension.mjs` | The custom editor `rnl.viewer` and the commands; a webview for each file opened, its page given by `page.mjs`, its messages answered by `host.mjs`. |
| `src/page.mjs` | The page's `index.html` as a webview shows it: its base, its content security policy, its Workers' bundles and the nonce of its scripts. |
| `src/host.mjs` | The page bridge and its authorized file operations. |
| `src/document.mjs` | The custom document's in-memory save snapshot and its changes sent back to the page. |
| `src/file-operations.mjs` | Bounded file reads, encoding preservation, and checked writes. |
| `src/folder-output.mjs` | Checked destinations for project extraction and solved folder copies. |
| `src/solved-output.mjs` | The saved solve's texts, original file identities, and output encodings. |
| `src/listings.mjs` | Disk inputs for the core's folder and PATH listings, and library manifest access. |
| `src/roots.mjs` | The folders the page may read, by the local program's rules. |
| `src/changes.mjs` | The files the page read that changed on disk, looked at each time the page asks, once a second. |
| `src/settings.mjs` | The viewer's settings, in a file of the extension's own, written under a lock. |
| `src/paths.mjs` | Paths as the page names them. |
| `formats.mjs` | The files offered the viewer, from the core's formats, in `package.json`. |
| `test/unit/` | The host's rules and answers, and `package.json`, without VS Code. |
| `test/run.mjs`, `test/suite/` | The extension in VS Code: started on a workspace of its own, its pages tell what they show (in VS Code's test mode only). |

## Publishing

The Viewer release workflow builds and verifies the VSIX before attaching it to the GitHub release. Publishing to either extension registry is a separate step for the authorized publisher. Use the VSIX from a stable `X.Y.Z` release for direct publication to the Visual Studio Marketplace. The Marketplace and `vsce publish` reject SemVer prerelease suffixes such as `-rc.1`. [Visual Studio Marketplace version rules](https://code.visualstudio.com/api/working-with-extensions/publishing-extension#pre-release-extensions)

Use an access token for your own authorized publisher account. Set `VSCE_PAT` for Visual Studio Marketplace or `OVSX_PAT` for Open VSX in your shell. [Visual Studio Marketplace publishing](https://code.visualstudio.com/api/working-with-extensions/publishing-extension) · [Open VSX CLI](https://github.com/eclipse-openvsx/openvsx/blob/main/cli/README.md)

```sh
vsce publish --packagePath "RNL-Viewer-<VERSION>-vscode.vsix"
ovsx publish "RNL-Viewer-<VERSION>-vscode.vsix"
```
