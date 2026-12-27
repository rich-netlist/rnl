# RNL Viewer, local

The web viewer served on the loopback address by one program, and drawn by a browser. It is for older enterprise Linux (CentOS 7, RHEL 8, RHEL 9), where the desktop viewer's libraries (WebKitGTK 4.1) are not to be had: the program is built **static** (musl), so it has no library to find on the machine, needs no root and no network, and runs on any x86_64 kernel from 3.2. Over `ssh -L` the browser may be on another computer, so a server with no desktop at all can be used.

```
rnl-viewer-local [OPTIONS] [FILE]...
```

| Option | |
| --- | --- |
| `--port N` | The port to listen on. When omitted or `0`, automatic loopback port allocation skips browser-restricted ports (Fetch §2.9 bad-port list, making at most 16 attempts while keeping rejected listeners bound; fails with an error asking for `--port N` if none is found). An explicit nonzero port binds that exact port once without silently replacing it. Use the same port on both sides of `ssh -L`. |
| `--no-browser` | Show no browser: print the address, which works once, to open in one. It is the **first line** of the output, alone. |
| `--browser PATH` | The browser to use: a name on the PATH, or a path (`$RNL_BROWSER` does too). |
| `--reload-on-change` | Read a file shown again at once when it changes on disk, keeping the view: File › Reload Changed Files Automatically, on for this run and not saved. |
| `--minimal` | Start with just the drawing and floating controls. Press **M** or choose **Full Viewer** to restore the full interface. |
| `--manifest PATH` | Authorize a local Format 3 manifest and its declared local resources without opening a document. Repeat for multiple manifests. A missing, hidden or disallowed target rejects the entire grant. |
| `--allow FOLDER` | Let the page read and write below `FOLDER` too; may be repeated. |
| `--site DIR` | Serve the web viewer from `DIR` instead of the copy in the program. |
| `--settings FILE` | Keep the settings in `FILE` (default `~/.config/rnl-viewer-local/settings.json`). |
| `--agent-control` | Enable [shell control](#shell-control) for this run. Off by default. |
| `--session-file PATH` | On `main`, write a private control session instead of printing the control line. Requires `--agent-control`. |

The files named on the command line are opened; the first is shown. A library's manifest (format 2, apps/web/README.md) opens its library, as on the desktop. Close the browser window, or press Ctrl-C, to stop the program; it also stops when the page has said nothing for three minutes. Those two are of a browser the program started: with `--no-browser`, nothing watches the page, and only Ctrl-C (or the end of the process) stops the program.

Each solved preview has its own ID. **Save Solved Copy As** uses the ID of the preview in that tab, including when confirming an overwrite. The server keeps up to eight recent results within a 512 MiB text budget, always retaining the newest result. If a preview expires, solve again before saving. Use a matching build of the page and program with `--site`.

### Format 3 permissions and networking

For example, `rnl-viewer-local --manifest design.json --agent-control --no-browser` lets the page read the manifest and its named files without granting access to their siblings. Explicit search paths and base directories grant folder access. Their real paths must match the declared locations and cannot be hidden, a filesystem root, the home folder or its ancestors. HTTPS references do not grant file access or cause downloads at startup.

The session advertises `capabilities.network`. Network access defaults to off. The authenticated page can POST a URL, purpose (`manifest`, `file`, `package` or `update`) and optional integrity and Accept information to `/api/network/fetch`. The server uses the shared HTTPS fetcher and returns base64 bytes. A disabled request reports `network-denied` with the origin. A user grant through `/api/network/grant` applies to one document (`scope: "session"`, using a fresh `X-RNL-Window` UUID on both requests) or saves `network-access` (`scope: "always"`). The agent control token cannot grant access. The solver reads the supplied in-memory build context only, without consulting machine search paths.

## In an agent's browser panel

The standalone package is for Linux, including older machines and headless servers. On Windows, macOS and Linux desktops, use [RNL Viewer in serve mode](../desktop/README.md#serve-mode).

An agent that writes or changes a netlist can show its schematic in the browser panel of the app it runs in:

1. Start the program in the background on the file: `rnl-viewer-local --no-browser FILE`. The **first line** it prints is the address, which works once, alone: `http://127.0.0.1:PORT/__start?t=TOKEN`.
2. Open that address in the panel. The program goes on to the page's own address, `http://127.0.0.1:PORT/?shell=local`, and the page keeps the key of the session in the tab's own storage.
3. After the file changes, the page notes it (F5 reads it again). To read the page again, **reload the same tab**, or open the page's own address in it; never the first address, which has been used (the program then says so, and names the page's own address). A new tab, or a panel that was closed, has no key: start the program again.

With `--no-browser` the program keeps running while the panel is hidden or in the background, where a browser slows the page's timers: the three-minute stop is only for a browser the program started itself. Stop it when it is no longer wanted: the text after the first line gives its process id, to end it with. An agent reuses the program it started, with the page's own address, rather than starting another for each look.

The page is not to be framed (`frame-ancestors 'none'`, below), so a panel that shows pages in an `iframe`, such as VS Code's Simple Browser, shows nothing: such a panel is not supported. Use the VS Code extension instead.

### Shell control

Start `rnl-viewer-local --no-browser --agent-control FILE` to use a browser panel and control it from a shell.
Add `--minimal` to start with the drawing and floating controls. Open the one-time page address and wait for
the page to be ready. Use the address from `control: URL token=TOKEN` on stdout as `$URL` below, with
the token in the client's `RNL_VIEWER_CONTROL` environment variable.

```sh
rnl-viewer-local --control "$URL" --list
rnl-viewer-local --control "$URL" --state
```

On `main` (after Viewer 0.7.1), set `SESSION` to a file in an existing
private directory outside `--site DIR`. Run the first command in one shell
and the helper from the repository root in another, using the same path.

```sh
rnl-viewer-local --agent-control --session-file "$SESSION" amp.sp
node skills/rnl/scripts/panel.mjs session status --session-file "$SESSION"
node skills/rnl/scripts/panel.mjs review --session-file "$SESSION" --json-out review.json
node skills/rnl/scripts/panel.mjs sync --session-file "$SESSION"
```

The server writes a version 1 `control` record (mode `0600` on Unix).
With `--no-browser`, stdout still includes the private one-time page URL.
Normal shutdown removes the file only if its kind, port and token still match.
The helper accepts `RNL_VIEWER_SESSION` as a fallback file path. Wait for
`ready: true` before reviewing. Use `sync` after a disk change to reload
the current file and verify the Viewer state. See
[review and refresh](../../skills/rnl/references/tools.md#review-and-refresh-a-live-session)
for pagination, filters and retries.

Discover the current command IDs and arguments from `--list`. Use
[Operating the Viewer for the user](../../skills/rnl/references/tools.md#operating-the-viewer-for-the-user)
for command examples and dialogs. The [agent API](../viewer-ui/README.md#the-agent-api) documents the client
options and responses. See [Security](#security) for the folders the program allows.

## The browser

The page needs a browser of 2021 or later: **Firefox 115 ESR or newer, Chrome, Chromium or Edge 89 or newer, Safari 15 or newer** (the core runs in a module Worker as WebAssembly, and the page uses top-level `await`). The program looks, in this order, for the browser named, the Firefox that comes in a `firefox/` folder beside it (the package that bundles one), then Chrome, Chromium, Edge and Firefox on the PATH. A browser below the minimum is **never opened onto a page that would stay blank**: the program says it is too old and gives the two ways out, the package with its own Firefox and `--no-browser` with `ssh -L`. A browser that is too old that is opened by hand gets a notice on the page itself (an ES5 script of `index.html` checks the features the page uses).

**What Firefox needs of the system.** Firefox, the one of the package or any other, needs what a desktop has: GTK 3 and a few X libraries. A computer with no desktop, such as a stock minimal install of RHEL 8 or Rocky 8, may lack some, and Firefox then does not start (`XPCOMGlueLoad error for file …/libxul.so: libX11-xcb.so.1: cannot open shared object file`): the program says so, with what the browser said, when a browser ends as soon as it is started. As root, `yum install gtk3 dbus-glib libXt libXtst libX11-xcb alsa-lib libXcomposite libXdamage libXrandr libXi libXcursor` (`dnf` on RHEL 8 and 9) adds them; without root, use `--no-browser` and `ssh -L`, the browser being on another computer. Firefox runs without a display, for a test, with `MOZ_HEADLESS=1`. The message `Sandbox: CanCreateUserNamespace() clone() failure: EPERM` that Firefox may print is its content-process sandbox, which needs unprivileged user namespaces: a container's default seccomp profile and RHEL 7's kernel (`user.max_user_namespaces` is 0 there) do not give them, and Firefox then runs its content processes without the sandbox (the CI containers set `MOZ_DISABLE_CONTENT_SANDBOX=1`). It matters little here: the window shows only this program's page, in a profile of its own; but do not browse other sites in it.

A Chromium-family browser is opened as an application window (`--app`); Firefox with `--no-remote`. Each run has **a browser profile of its own** (a new folder of mode 0700 in `~/.cache/rnl-viewer-local/profiles`, removed when the program ends), so a run never meets the lock of an earlier one (Firefox would then ask, in a window, whether to close it, and the page would never be shown), and the user's own browser profile is never touched. The profiles of runs that ended without removing theirs are removed by the next run **on the same computer** (the folder's name has the computer's and the process's), never those of another computer that shares the home folder. A browser that was started and ended at once, with no page asking for anything, stops the program after three minutes; a page that is silent for three minutes does not, while it had changes not saved (the page says so each time it asks what changed): the program says so once and keeps running.

## What it keeps of the desktop viewer, and what it does not

It is the desktop viewer for a machine where the desktop app cannot run: the page has the desktop's commands and follows the desktop's rules (its shell is of the platform `desktop`), and none of the web viewer's own: no Open URL, no Load Manifest (a library's manifest opens, as on the desktop), no public packages looked for online, and no files of the browser's computer. Only what a browser cannot do differs.

| | |
| --- | --- |
| Kept | Open by the path on the command line, and from a chooser that lists the machine's files (File › Open, Include File, Include Folder); a **library read in place** (format 2): its manifest (`rnl.lib.json`, `<name>.rnl.lib.json`, `rnl-library.json` or other JSON by content) on the command line or chosen with File › Open, or the folder chosen with File › Open Library Folder, its units read where they are; the **PATH folders of the Library**, added with the same chooser (the Library's Add PATH buttons, and File › Add Folder to PATH (with Sub-folders)), listed and searched as on the desktop and kept in the settings; **File › Use Standard Package** (on by default, independently of Auto Include, unlike the CLI which requires `--include-std`; persists `@USE-PACKAGE` in the entry header only when saving the entry or a solved copy); **Comments and comment files** (2.10), writing changes to disk and watching the active netlist's folder within allowed folders for new comment files; **Save** and Save As write the file where it was read from, in the encoding it had, and ask first about a file that changed on disk (decision 0011); a format chosen for a file of the machine is kept for the next start; **Save Project**, with pre-save file review, optional Extra/Clipboard exclusion, reopen conflict verification, original bytes kept for unedited pool files, and PATH folders' files read from the machine, **Export Image** and **Solve › Save Solved Copy As** write where the user says, on the machine, and **Open Project** writes the project's files into a folder of the machine the user chooses, as the desktop's do (the shared crate `rnl-viewer-files`); **New Window**, in a new tab, which reads the files from the machine again, with the changes applied and not saved over them, as the desktop's does; **Solve** with the core's own solver, in the program, on the machine's cores, the files read as the page's build read them (the Library, the PATH folders, Use Standard Package and Auto Include, `rnl_view::RequestFiles`), one circuit (`level`) or all of them, telling the page the events of the solve as they happen (`stream`, as lines of JSON: the page's progress panel), with **Apply Solve Result** copying solved text into memory buffers; **Solve > Settings**, drawn from the solver's own table of settings (`GET /rnl-solver/table`) and checked by it before they are kept (`POST /rnl-solver/check`), with a time for the whole file (`timeall`); and **Solve > Respace** (`respace`), each circuit from the record of the solver in its file, spaced again as the settings say; a note when a file the page has read changes on disk (F5 reloads it), or, with File › Reload Changed Files Automatically (kept in the settings) or `--reload-on-change` (for the run), the file read again at once, keeping the view; the settings in a file of the user's own. |
| Different | The core runs in the browser, as WebAssembly, as on the web: a big design is slower than in the desktop viewer, and bounded by the browser's memory. The menu bar and the dialogs are the page's own, and the chooser lists the machine's files. |
| Not there | Native file dialogs and menus, file associations and Exit (the browser's tab is closed instead). A file dropped on the page is not opened: a browser does not say where it is, and the page says so. |

## Security

The program listens on `127.0.0.1` only, but that address is shared by every user of the machine and by every page the user's browser has open, so:

- A request is served only if its `Host` is `127.0.0.1`, `localhost` or `[::1]` (with any port: `ssh -L` changes it), which keeps a page of another site, reaching the program by a DNS name it controls, out.
- The first address is `http://127.0.0.1:PORT/__start?t=TOKEN`, whose 256-bit token **works once** (and is spent by the right token only: a wrong one, which any page can send, does not use up the user's address). The browser is told to open a file of the user's own that goes on to that address, so the token is **never on a command line**, where `ps` shows it to the other users of the machine. The file is in a **new folder of mode 0700**, with a name nobody could have made first (made by the call that fails if it exists, in `$XDG_RUNTIME_DIR` or the cache folder), and is made by `create_new`, which does not follow a link; the folder above it is not changed. Both are removed once the address has been used.
- The address gives the page a **key of the session**, which the page sends in the header `X-RNL-Key` with **every** request that reads or writes the user's files, or solves (the files are fetched with it too). It is **not a cookie**: a browser sends a cookie to every port of the same address, so any page the browser has open from another local port (another user's server, another `ssh -L` tunnel) would have been handed it. The key is in the fragment of the address the program goes on to, which no server is sent, and the page keeps it in its own `sessionStorage`; a tab that is closed has lost it, and the program is started again.
- A request that changes something also needs the header `X-RNL: 1`, comes from the program's own origin and is not cross-site.
- A request is judged from **its head**: the `Host`, the key and the route are checked before any body is read. A body is read only for a request that is let in: 1 MiB for most, 512 MiB for a save or a solve, and the bodies being read at one moment may not add up to more than 1 GiB. The head must come in 10 seconds *in all*, not per read; the connections waiting for a head are limited and the one that has waited longest is closed to make room, and places are kept for the page that holds the key, so a client that sends a byte at a time cannot stop the page from asking, and with it the program. A connection is **kept** for the next request (HTTP/1.1 keep-alive), as a browser asks, unless the request was not read whole or its answer is streamed: it waits for that request in one of the same places, 5 seconds at most, and serves 1000 requests at most. A page reads some 250 files, and a connection for each would use up the ports of a Windows computer, which has 16384 of them for connections by default. A body is judged by its **pace**, not by a time for all of it: it is given up when nothing comes for 30 seconds, or when less than 64 KiB a second comes on average over 30 seconds, so a large save or solve over a slow `ssh -L` is taken. What is not of the session is given a time for its whole answer (30 seconds, and 64 KiB each second), so that a client that does not read cannot hold a place.
- The page may read and write only below the **folders allowed**: the folder of each file opened and the one above it (not above the user's home folder, nor the root of the file system), the folders chosen to include, those named with `--allow`, and those a library's manifest names (below). A file or folder the *page* chooses (not one named on the command line or with `--allow`, which are the user's own words) must have no hidden part in its path, and a folder that is the root, the home folder or one that holds it is not given (a file in one is given alone). Nothing hidden (a name that starts with a dot) below an allowed folder is served, and a path is checked as the file system resolves it, so a link that leaves an allowed folder does not count. The chooser lists any folder the user can read, to find the file to open: **the page can see the names, sizes and times of the files of any readable folder** (never hidden names; at most 10 000 entries of a folder, which the listing says), and it is served nothing that it lists unless it is allowed. A **PATH folder** is listed for the Library (`/api/path`) only when the settings have it as PATH, and its sub-folders only when they have it with them; it is then allowed as a folder chosen to include is (not hidden, not the root, the home folder or one that holds it). Its listing has nothing hidden, enters no folder through a link, and leaves out a file whose link leads out of the folder; it gives the folders that lookup searches for it, in order (the folder, then its sub-folders when it has them), which the page gives the core as `package_dirs` and `search_paths`, so that a package or a bare include is found as the desktop finds it. A folder chosen to include (`/api/folder`) is allowed as one chosen with `/api/allow` is, and its files listed as the desktop's Include Folder lists them: up to 8 levels of folders below it and 2000 files, with the same rules. It answers `{files, truncated, limit}`: the paths of the files listed, the folder's name in `truncated` when it had more files than are listed, and `limit`, the most files a folder brings in (`rnl_view::folder::Listing`). Both listings are the core's (`rnl_files::walk`). Only regular files are read or written (never a device), and a file read is at most 256 MiB.
- **Saving** writes a file whole or not at all where it can do that without changing anything else of the file: to a new file in its folder with the **owner, group and mode** of the file, flushed to the disk (and the folder), and renamed over it. A file with other names (hard links), another user's or another group's file the user cannot give to a new one (a project folder shared by a group), or one in a folder the user cannot write in, is written **in place** instead, **without emptying it first**: the new bytes go over the old from the start, the file is cut to length, and read back; on any failure (a full disk, a quota) the old bytes, kept in memory, are put back, and the error is given. ACLs and extended attributes are not kept by a rename (the new file has the folder's defaults). **Save As** does not replace a file that is there unless the user says so (the page asks), and **never writes through a link**: a link at the name is refused, whatever it points to.
- **Agent control.** Off unless the program is started with `--agent-control`. Its separate control token goes to stdout by default or to the private session file when requested. Commands run under the page's usual file permissions. Control requests require `X-RNL-Control` or, on `main`, `Authorization: Bearer <TOKEN>`. The server denies cross-origin preflights for these headers. See [the agent API](../viewer-ui/README.md#the-agent-api).
- A path an **agent** gives a command in place of the chooser (the page's agent API, `apps/viewer-ui/agent-api.js`) is taken only below a folder allowed already (`/api/agent-path`), with nothing hidden on the way, and it allows nothing: a file it opens does not allow its folder and the one above, as a file the user chooses does, and it never opens as a library's manifest. A file there is replaced only when the agent says so.
- A **library's manifest** (`/api/library`, `crates/rnl-viewer-serve/src/library.rs`), opened from the command line, with File › Open or with File › Open Library Folder, allows exactly the folders it names: each unit's `dir`, `packageDirs` and `searchPaths`, and each unit's `symbol` file alone. Not the manifest's own folder, nor the one above it, as a netlist opened would, nor anything above a folder named. Each path is checked as the file system resolves it, so a link counts where it leads: a path that is not relative or has a hidden part, a folder that is hidden there, and one that is the root of the file system, the user's home folder or one that holds it, are refused, and then nothing of the manifest is allowed and the page says why. A folder named that is not there is passed over. A file is told to be a manifest by its content (JSON of format 2 with `units`, at most 256 MiB, as the desktop tells it: `rnl_viewer_files::library`), and one that is not opens as itself. File › Open Library Folder lists the JSON files of the folder chosen itself (`/api/library-folder`) and reads each (`/api/manifest`) without allowing anything; the one opened is allowed as above. The answer gives the files of the package folders, which the page gives the core of a unit's build, as the web gives those of the folder chosen.
- The page is not to be framed (`frame-ancestors 'none'`). Its address takes `shell=local`, the initial `minimal=1` option and the token of New Window's handoff. The web viewer's `?url=`, `?manifest=`, `?embed=` and `?api=` options are taken away by a redirect.
- The program reads and writes nothing else of the user's: its settings, the browser profiles and the file with the address are in `~/.config/rnl-viewer-local` and `~/.cache/rnl-viewer-local` (and `$XDG_RUNTIME_DIR`).

## Building and testing

The web viewer is embedded when the program is built: `node apps/web/build.mjs --no-solver` writes `apps/web/dist` (without the solver as WebAssembly that the published site's page solves with, as this program solves for its page), then

```
cd apps/local
RNL_SITE_DIR=../web/dist cargo build --release                       # or --target x86_64-unknown-linux-musl, static
cargo test --manifest-path ../../Cargo.toml -p rnl-viewer-serve       # server tests in the repository workspace
cargo test -p rnl-viewer-local                                       # the program in its own workspace
npx --prefix ../../tests/viewer playwright test --config playwright.config.mjs   # the page against the program (RNL_LOCAL_BIN names it)
```

The program is the crate [`rnl-viewer-serve`](../../crates/rnl-viewer-serve) (`crates/`), the server and its command line, which embeds the page (its `build.rs`, from `RNL_SITE_DIR`, by default `apps/web/dist`); `apps/local` is the program that runs it, a workspace of its own. It has no dependency but the core's own crates and `serde`: no HTTP crate. A **static musl** build also has `mimalloc` as its allocator (a dependency of musl builds only): musl's own allocator made the solver, which allocates the most of the core, about a quarter slower than glibc's did.

```
rustup target add x86_64-unknown-linux-musl     # and musl-tools (musl-gcc) for mimalloc's C
RNL_SITE_DIR=../web/dist CC_x86_64_unknown_linux_musl=musl-gcc cargo build --release --target x86_64-unknown-linux-musl
```

`local-linux.yml` checks in CI that the musl program is static, **times a solve with it against the glibc build** of the same program (the job fails if it is more than 1.3 times as slow; then the program is to be built for glibc 2.17 instead, so that it needs no more of a system than CentOS 7's), makes the packages, and tests the one with Firefox in containers of `centos:7`, `rockylinux:8` and `rockylinux:9`: the program starts the Firefox beside it itself, as a user would, and the page opens the netlist named on the command line and solves it (`ci/`: `container.sh`, `drive.mjs`, which looks at the page through Firefox's Marionette protocol, and `bench.mjs`). A container shares the kernel of the host (a recent one on GitHub's runners), so CentOS 7's own 3.10 kernel is not what is tried; what is tried is its C library (2.17) and its userland, which a static program uses nothing of but the system calls.

## Packages

The program is released with the desktop viewer, at its version: each release `viewer-v<version>` has three files for Linux x86_64 beside the desktop viewer's, which `viewer-release.yml` builds and tests through `local-linux.yml` and lists in its `SHA256SUMS.txt` (the program's version in `Cargo.toml` is the Viewer's, which `scripts/release.py` checks):

| File | Holds |
| --- | --- |
| `rnl-viewer-local-VERSION-linux-x86_64.tar.gz` | the program, this README, the licenses, and `get-firefox.sh` with `firefox.lock`, which downloads Mozilla's official Firefox ESR, checks it against Mozilla's own checksum and unpacks it beside the program, where the program looks first (`--from FILE` for a computer with no network, which has the file copied from another) |
| `rnl-viewer-local-VERSION-linux-x86_64-with-packages.tar.gz` | the same with the public packages in the folder `public-packages` beside the program, as the desktop's single executable is given with and without them: the program finds them there without a network, lists them in the Library and in Help › Public Packages, and searches them for packages after the PATH (`scripts/bundle_packages.py` fetched them, with their lock file and licences) |
| `rnl-viewer-local-VERSION-linux-x86_64-with-firefox.tar.gz` | the same with the public packages and that Firefox already in the folder `firefox`, and `FIREFOX-NOTICE.txt`: nothing else to get or install |

The Firefox is **Mozilla's official ESR, unmodified**: it is unpacked as it is, nothing is added to it or taken from it, and the program starts it in a profile of its own, so that it is not changed either by use. Mozilla's [policy for the distribution of unaltered software](https://www.mozilla.org/en-US/foundation/trademarks/distribution-policy/) allows that if it is not changed, not charged for, no personal data is collected by the distribution, and **the most recent version** is distributed: so a release is made with the newest ESR that Mozilla publishes (`ci/firefox.lock`, which `viewer-release.yml` checks against Mozilla's own list of versions), and a package with Firefox is not to be kept for long; a computer whose own Firefox is 115 ESR or newer needs neither. Firefox is under its own licenses (the Mozilla Public License 2.0 and others: `about:license`), and its source is at <https://archive.mozilla.org/pub/firefox/releases/>.
