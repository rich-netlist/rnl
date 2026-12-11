# Checking and drawing RNL files

Choose a checker or renderer for validation, and a viewer when the user wants to explore the circuit interactively. An agent can run the checker, construct a web link, or install and launch the desktop viewer when requested.

| You have | Use | It gives |
| --- | --- | --- |
| a shell on Windows x64, Linux x86_64 or macOS | the `rnl` command, downloaded from a core Release (or built from source) | diagnostics with line numbers, SVG drawings, JSON of the model; the most complete |
| Node 18 or later and a network | the npm package `@rich-netlist/runtime` | the same core as WebAssembly: a Document with diagnostics and an SVG for each level |
| a person with a browser | the web viewer <https://rich-netlist.github.io/rnl/viewer/> | the drawing, the text and the problems list, with nothing to install |
| Windows, Linux or macOS with a desktop session | the [desktop viewer downloads](https://rich-netlist.github.io/rnl/en/tools.html#desktop) | the same page in an app that reads local files, edits/saves text and solves as a preview; an agent can launch it with the netlist path |
| an agent app with a browser panel | the [Viewer in serve mode](#the-local-viewer-in-an-agents-browser-panel) | the same page in the panel, reading the netlist from disk by its path and drawing it again when it changes |

All four are the same core, so they read a file the same way. The language is a draft that changes between versions (0.x makes no promise of compatibility), and so does the toolkit. Core releases use `core-vX.Y.Z`: the CLI and npm package share X.Y.Z, independently of Viewer and language versions. Historical npm previews used `runtime-v0.1.0-preview.N`. The npm dist-tag `latest` follows the latest core release; install an exact version to pin one.

## Optional inspection overlays

In a core build containing this feature, request shared usage frames and terminal currents:

```sh
rnl render circuit.sp -o drawings --usages semantic --currents
rnl render circuit.sp -o drawings --usages all --usage-roles --currents --overlay-style overlays.json
```

`semantic` shows only usages with no drawing of their own or in descendants; `all`
includes virtual symbols and drawing wrappers. All export overlays default off, preserving
the original SVG bytes. These are inspection aids, independent of language styles and solver
constraints. An optional JSON style file accepts `palette` (nonempty hex colors), `width`
(positive SVG pixels), `dashes` (positive dash/gap lengths; `[]` for solid) and
`current_color` (hex); omitted fields keep fixed renderer defaults. For example:

```json
{"palette":["#4263eb","#2f9e44"],"width":2,"dashes":[1,5],"current_color":"#d9480f"}
```

The npm request accepts `overlays: {usages: "all", currents: true, roles: true, style: {...}}`.
The Document always supplies style-free `levels[].usages[].frame` and `levels[].currents`
geometry in SVG pixels (y down), with identical native/WASM results. In/out arrows follow
oriented terminal exits; unspecified or unplaced/directionless pins have none. Declaration
ports use explicit `$IO_PORT` symbols on the port net: `in` points into the circuit from the tag.
Viewer keeps its own usage colors, visibility and selection preferences. View > Show Current
Directions starts off and remembers its state. These changes arrive in the next separately
approved core/Viewer releases; no release is implied by the source changes.

## Reading the standard source

The full normative Markdown is `spec/rnl-0.4.md` in the RNL repository. Read that
file directly when a checkout is available. For a standalone skill installation,
fetch [the raw English text](https://raw.githubusercontent.com/rich-netlist/rnl/main/spec/rnl-0.4.md)
or [its Chinese translation](https://raw.githubusercontent.com/rich-netlist/rnl/main/spec/rnl-0.4.zh.md).
English prevails. These are the complete texts assembled from `spec/0.4/en/` and
`spec/0.4/zh/`; the bundled `language.md` is only a short guide. Search the full
text for the relevant section or keyword, then read it in context.

If raw.githubusercontent.com is unavailable, GitHub's contents API can return
the Markdown directly, without reading an HTML page:

```sh
gh api 'repos/rich-netlist/rnl/contents/spec/rnl-0.4.md?ref=main' -H 'Accept: application/vnd.github.raw+json'
```

For a specified revision, replace `main` with that tag/commit in the raw URL or
API request, and use matching word-list/package sources. Do not silently switch
a task pinned to an older revision to the latest standard. Do not keep another
manually maintained full-standard copy in this skill.

## The `rnl` command

### Download a ready-to-run CLI

These fixed links follow the latest core release; the source build below gives a
specific revision. The archives contain the executable, MIT, CC0 and OFL licences
and a font-metrics copyright notice. They need no Rust installation.

| Platform | Archive |
| --- | --- |
| Windows x64 | [rnl-x86_64-pc-windows-msvc.zip](https://github.com/rich-netlist/rnl/releases/latest/download/rnl-x86_64-pc-windows-msvc.zip) |
| Linux x86_64, static musl | [rnl-x86_64-unknown-linux-musl.tar.gz](https://github.com/rich-netlist/rnl/releases/latest/download/rnl-x86_64-unknown-linux-musl.tar.gz) |
| macOS Apple Silicon | [rnl-aarch64-apple-darwin.tar.gz](https://github.com/rich-netlist/rnl/releases/latest/download/rnl-aarch64-apple-darwin.tar.gz) |
| macOS Intel | [rnl-x86_64-apple-darwin.tar.gz](https://github.com/rich-netlist/rnl/releases/latest/download/rnl-x86_64-apple-darwin.tar.gz) |

Windows PowerShell, in an empty download directory (the C runtime is statically linked):

```powershell
$base = 'https://github.com/rich-netlist/rnl/releases/latest/download'
$archive = 'rnl-x86_64-pc-windows-msvc.zip'
Invoke-WebRequest "$base/$archive" -OutFile $archive
Invoke-WebRequest "$base/SHA256SUMS.txt" -OutFile SHA256SUMS.txt
$line = @(Get-Content SHA256SUMS.txt | Where-Object { $_.EndsWith("  $archive") })
if ($line.Count -ne 1) { throw 'Archive checksum is missing or ambiguous' }
$expected = ($line[0] -split '  ')[0]
if ((Get-FileHash $archive -Algorithm SHA256).Hash.ToLower() -ne $expected) { throw 'SHA256 mismatch' }
Expand-Archive $archive -DestinationPath rnl-cli
.\rnl-cli\rnl.exe --version
.\rnl-cli\rnl.exe check my.sp
```

Linux or macOS, in an empty download directory:

```bash
set -eu
case "$(uname -s):$(uname -m)" in
  Linux:x86_64) target=x86_64-unknown-linux-musl ;;
  Darwin:arm64) target=aarch64-apple-darwin ;;
  Darwin:x86_64) target=x86_64-apple-darwin ;;
  *) echo 'No prebuilt CLI for this platform; build from source.' >&2; exit 1 ;;
esac
base=https://github.com/rich-netlist/rnl/releases/latest/download
archive=rnl-$target.tar.gz
curl -fL "$base/$archive" -o "$archive"
curl -fL "$base/SHA256SUMS.txt" -o SHA256SUMS.txt
if [ "$(uname -s)" = Darwin ]; then
  grep "  $archive$" SHA256SUMS.txt | shasum -a 256 -c -
else
  grep "  $archive$" SHA256SUMS.txt | sha256sum --check -
fi
tar -xzf "$archive"
if [ "$(uname -s)" = Darwin ] && xattr -p com.apple.quarantine rnl >/dev/null 2>&1; then
  xattr -d com.apple.quarantine rnl
fi
./rnl --version
./rnl check my.sp
```

These binaries have no code signature: Windows may show SmartScreen; macOS browser
downloads may require the quarantine removal above. Verify SHA256 before running. For a
reproducible installation, use `releases/download/core-vX.Y.Z/` for both files instead of
`releases/latest/download/`. Linux arm64 currently needs a source build.

### Build from source

With Rust 1.85 or later:

```bash
git clone https://github.com/rich-netlist/rnl
cd rnl
cargo build --release -p rnl-cli       # writes target/release/rnl
target/release/rnl check my.sp
```

The commands (`rnl --help` has the full text):

```text
rnl check FILE [options]          print the diagnostics; exit 1 on errors
rnl render FILE -o DIR [options]  write one SVG per drawing level
rnl view FILE [options]           print the Document a viewer shows, as JSON
rnl dump FILE [options]           print the effective model and diagnostics as JSON
rnl catalog [options]             print the symbols, definitions and sets of the packages, as JSON
rnl strip-generated FILE -o OUT   write FILE without its type="generated" records
rnl replace-records FILE --level TITLE --records RECORDS --in-place
                                  replace the RNL records of one level of a netlist that has them
rnl problem | solve | snapshot | write | ...   what a solver reads, solving, the editor interface
```

FILE is a SPICE netlist, a Spectre netlist (`.scs`) or a package file (`.rnl`). Options worth knowing: `--package-dir DIR` looks for packages in DIR as well (repeatable), `--path DIR` looks for packages and included files there, `--dialect spice|spectre` instead of guessing from the file.

`rnl check` prints one line per diagnostic, `error`, `violation`, `warning` or `hint`, with the file and line and its kind (a number and a short name), and ends with a count. It exits with 1 only when there are errors or violations; read the warnings as well. For the example in `SKILL.md`:

```text
hint ota5t.sp:4: RNL9404 unplaced-objects: ota5t: 15 objects have no position and are left to a solver; they are not drawn: #M1, #M2, #M5, %g0, %l, %l, %l, %l, %l, a usage of $IO_PORT, a usage of $IO_PORT, a usage of $IO_PORT, …
status ota5t: 15 without a position; constraints: 34 unsolved
0 errors, 0 violations, 0 warnings, 1 hint
```

The hint is expected for a file without positions. `render` draws only what has coordinates: solve the file first (`rnl solve`, below), then render the solved file, as in [good-drawings.md](good-drawings.md#check-solve-and-look). `rnl catalog` prints what [packages.md](packages.md) lists, from the packages the command bundles.

`rnl groups circuit.sp` prints the tree of groups of each level, the one the solver lays out: the level, `(level)`, then each group under the smallest group that holds it. Each line names the group (a group a structure makes goes by its usage and definition, `%dp · $DIFFERENTIAL_PAIR_N`), lists the devices it holds directly, those in no group under it, counts its virtual parts (ports, grounds, supplies, dots; `--all` names them too), and ends with its number of devices and, in brackets, where the file writes it. Groups that are not blocks follow under `outside the tree:`, such as one that `CROSSES` another. Run it after writing the constraints: a level or group that holds many devices directly is a place to add a group ([good-drawings.md](good-drawings.md#groups)); `rnl check` gives the hint `crowded-node` where one holds more than 20. `--level TITLE` shows one level, `--json` gives the tree as JSON.

```text
$ rnl groups amp.sp --level amp
amp · language 0.4 · 4 groups
  (level) · #M8 #CL + 21 virtual · 2 devices
    %ota · #M3 #M4 · 2 devices (written at amp.sp:17)
      %dp · $DIFFERENTIAL_PAIR_N · #M1 #M2 #M5 · 3 devices (applied at amp.sp:16)
    %out · $TRANSCONDUCTOR_Z_AMPLIFIER · #M6 #M7 · 2 devices (applied at amp.sp:18)
    %port_column · 5 virtual · 0 devices (made by a rule of rnl-std-fill)
```

`rnl solve FILE -o DIR` places what has no position and writes the answer back as `type="generated"` records, in files under DIR. It is a first solver: its result can differ from one run to the next when it hits its time limit, and a person should look at it before keeping it. The next solve replaces those records as a whole; to keep part of a result, copy it into a record of your own ([good-drawings.md](good-drawings.md#fine-tuning-a-solved-drawing)).

The solver's settings go in `--solver-config` as named parameters, such as `--solver-config 'limit="time",seconds=30'`, in a `@SOLVER-CONFIG(...)` statement of the file, or in the viewer under Solve > Settings; `rnl solver-defaults` lists them with their defaults. Two of them change how the default layout ranks the drawings it makes: `lines_order`, the order of what it compares after the rules (such as `crossings_and_bends`, `length`, `symbol_lines` and `area`; an item left out does not count), and `virtual_weight`, from 0 to 1 (0.5 by default), what a row or column counts when only virtual parts take it: the objects that are not in the netlist, such as supply and ground symbols and port tags; one that an instance of the netlist or a bundle takes counts 1.

`rnl solve` and `rnl strip-generated` write each file in the encoding it was read in: UTF-8, or Latin-1 for a file that is not valid UTF-8. If the written text needs a character Latin-1 cannot hold, they write nothing and name the character; add `--encoding utf8` to write UTF-8 instead.

### Moving a file of 0.3 to 0.4

The core reads only the language 0.4 from 0.6.0 on. A file of 0.3 (its header record says `@VERSION("0.3")`, or it has none and was written for 0.3, such as an export from `rnl-virtuoso` 0.9.6 or earlier; `rnl-virtuoso` 0.10.0 and later export 0.4) can be opened as it is in the frozen 0.5-series web viewer at <https://rich-netlist.github.io/rnl/viewer-0.3/>, or moved once with `rnl upgrade` of core 0.5.7, the last 0.5.x core release, downloaded from [its release page](https://github.com/rich-netlist/rnl/releases/tag/core-v0.5.7) (the npm package `@rich-netlist/runtime` has no `rnl` command). Do not convert a 0.3 file to 0.4 by hand.

```sh
rnl upgrade old.sp                              # preview: one-line summary, nothing written
rnl upgrade old.sp -o upgraded --report up.json # write the file of 0.4 under upgraded/, with a JSON report
rnl upgrade old.sp --in-place --report up.json  # rewrite old.sp in place when the upgrade succeeds
rnl upgrade old.sp --approximate -o upgraded    # also make choices that may change meaning, such as _N or _P, reporting each with its risk
```

- It writes the header record of 0.4 with `@USE-PACKAGE(name="rnl-std-all", version="0.4")`, renames what the series renamed, and writes rules that keep the fill of 0.3 where 0.4 fills differently. By default it drops `type="generated"` solver records so the upgraded file gets a fresh solve; `--keep-generated` upgrades those records and keeps their placements instead.
- `--report` lists differences only where meaning or geometry changed; differences that come solely from the 0.4 standard package's default look (such as label positions and styles) appear separately under `default_look_changes` and do not fail the upgrade.
- What it cannot decide alone, it leaves as it was, with a `/* rnl upgrade: … */` comment before the statement, such as `$DIFFERENTIAL_PAIR`, which 0.4 splits into `$DIFFERENTIAL_PAIR_N` and `$DIFFERENTIAL_PAIR_P` with the roles `left`, `right` and `tail`. Rewrite those statements by hand with [packages.md](packages.md), then delete the comments.
- The compatibility rules it writes are long. When a person or an agent maintains the file, it is often clearer to write the header record and the structures again in 0.4 and drop those rules; check the drawing after either way.
- Check the result with a current core, until it has no errors, violations or warnings. The renames of the series are listed in `libraries/standard/README.md` of the repository.

## The npm package `@rich-netlist/runtime`

The core as WebAssembly, for Node and browsers. It reads the same files, in memory.

```bash
npm i @rich-netlist/runtime@X.Y.Z  # replace X.Y.Z with the chosen published core version
```

A complete checker, `check.mjs`; run it with `node check.mjs top.sp [outdir]`:

```js
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename } from "node:path";
import { startCore } from "@rich-netlist/runtime";

const [file, outdir] = process.argv.slice(2);
const entry = "/" + basename(file);
const core = startCore();
const document = await core.build({ entry, files: { [entry]: readFileSync(file, "utf8") } });
core.terminate();

for (const d of document.diagnostics) console.log(`${d.severity} ${d.file}:${d.line}: ${d.message}`);
if (document.failed) console.log(`failed: ${document.failed}`);
if (outdir) {
  mkdirSync(outdir, { recursive: true });
  document.levels.forEach((level, i) => writeFileSync(`${outdir}/${i}.svg`, level.svg));
}
const errors = document.diagnostics.filter((d) => d.severity === "error").length;
process.exit(errors || document.failed ? 1 : 0);
```

`build` takes `files`, the texts of the workspace by path, with the entry among them: put the files a netlist includes there too, under the paths it includes them by. `core.catalog({ catalog: {} })` lists the symbols, definitions and sets of the packages; `core.snapshot(...)` gives the model by ids an editor can write back. The package bundles the standard packages of the series 0.4, so a netlist that names them needs no package files. Its README, with the requests and the settings a Vite frontend needs: <https://github.com/rich-netlist/rnl/tree/main/packages/runtime#readme>.

## The web viewer

<https://rich-netlist.github.io/rnl/viewer/> is a static page with the core as WebAssembly; nothing you open is sent anywhere. A person opens a file with File › Open File..., drops files or a folder on the page, pastes with File › Load from Clipboard (Ctrl+Shift+V), or gives an address: `?url=ADDRESS` in the page's address opens a netlist on a web server, with the files it includes fetched relative to it, when the server allows it (CORS). It draws each level, lists the problems under the text (click one to see its line), and edits the text: Edit › Edit Text, then Apply Changes; Save downloads the file shown. Its samples are the conformance corpus, such as <https://rich-netlist.github.io/rnl/viewer/?url=samples/cases/03-five-transistor-ota.sp>.

### Links that open a specific netlist

Choose by what the agent can deliver. The viewer supports both URL fetching and
a public `postMessage` API that accepts RNL text from another page:

| Available content | Link or control to give the user | What opens |
| --- | --- | --- |
| An HTTP(S) netlist and its dependencies | A direct `viewer/?url=...` link | The complete viewer loads the file immediately |
| RNL text in an agent-created HTTP(S) page | A link to that page, containing `viewer/?embed=1` in an iframe | The page sends the text after `ready`; the circuit appears automatically in a canvas-only viewer |
| RNL text in a page, with the complete viewer wanted | An **Open in RNL Viewer** button on that page, using `viewer/?api=1&origin=...&token=...` | A new tab receives the text through its opener and shows the complete viewer |

A link in a chat can point to the first two destinations. The third needs a
click in the calling page to open the tab reliably; navigating from a chat to a
launcher page does not authorize an automatic popup there. An `api=1` address
alone contains no circuit and is not a standalone share link. Use an existing
authorized host, or serve a local page for that user's machine; a local server
must stay running. Publishing a page containing the circuit publishes its text
too, even though the transfer to the viewer uses browser messages.

#### A direct link to a hosted netlist

Give the user a clickable viewer URL whose `url` query parameter is the entry
file's HTTP(S) address, URL-encoded as one value:

```js
const entry = "https://example.org/circuits/top.scs"; // actual hosted netlist
const link = new URL("https://rich-netlist.github.io/rnl/viewer/");
link.searchParams.set("url", entry);
console.log(link.href);
```

A working public example is
[open the hierarchical sample](https://rich-netlist.github.io/rnl/viewer/?url=samples%2Fcases%2F04-hierarchy.sp).
Use a raw file URL, not a GitHub `blob` HTML page. Encode the whole address,
including any `?`, `&` or `#`, rather than concatenating it unescaped.

The entry and every required include or symbol/style file must be reachable by
the user's browser. Includes resolve relative to the entry's final URL after
redirects, so preserve the directory structure. A different origin must permit
the viewer with CORS. A successful shell download alone does not prove CORS;
when browser access is available, open the finished link and check the drawing
and Problems. An HTTPS file host avoids mixed-content restrictions from the
public HTTPS viewer. Prefer a commit-pinned URL for a reproducible example.

This is a link to hosted content, not an upload facility. Use an already hosted
file or a publication the user has authorized; do not publish a private circuit
merely to make a link. Local paths, `file:` URLs and `data:` URLs are not accepted
by this entry point. To pass text held by a page, use the public API below;
neither a text/base64 URL parameter nor the internal `viewer-session` handoff
provides a durable inline-content share link.

For files that should remain local, use the desktop viewer, or open the folder
in the web viewer. If serving a local copy of the viewer and circuit, use one
loopback origin; such a link works only on that computer while the server runs,
and is not a public share link. When only a static picture is needed, return the
SVG from `rnl render` instead.

### Opening text from another page

Read the upstream [web viewer API documentation](https://github.com/rich-netlist/rnl/blob/main/apps/web/README.md#unified-api-and-complete-viewer-tabs)
when implementing a launcher (also available as [raw Markdown](https://raw.githubusercontent.com/rich-netlist/rnl/main/apps/web/README.md)).
This public interface is separate from File > New Window's internal session
handoff. Check the deployed viewer's
[`viewer-api.json`](https://rich-netlist.github.io/rnl/viewer/viewer-api.json)
for `requestId`, `packages` and `opener`; an older complete viewer may never send
`ready`.

For a complete viewer tab:

1. Prepare the text before enabling the page's button. In its click handler,
   synchronously call `window.open` with `api=1`, the calling page's exact
   HTTP(S) `origin`, and a random 16–128-character alphanumeric/hyphen `token`
   (`crypto.randomUUID()` fits). Do not put an `await` before opening or use
   `noopener`. The calling page's COOP must retain the opener: omit it or use
   `same-origin-allow-popups`, subject to that page's isolation requirements.
2. Register the message listener before opening. Accept messages only from the
   returned window and the viewer's exact origin, with `rnl: 1` and the matching
   token. Wait for `ready` and check its features before sending `open`:

   ```js
   viewerWindow.postMessage({
     rnl: 1, type: "open", token, requestId: crypto.randomUUID(),
     name: "circuit.scs", text: completedRnlText,
     packages: [] // or exact public package { name, version } pairs
   }, "https://rich-netlist.github.io");
   ```

3. Match `loaded` or `error` to that request ID. Report blocked/closed tabs and
   timeouts. When reusing a ready window, send another `open` without navigating
   it again; this preserves the viewer's confirmation for unsaved edits.

For a page that displays the circuit immediately, use an iframe with `embed=1`
and the page's exact `origin`. After `ready`, send the same `open` payload to
`iframe.contentWindow`, without `token`; verify the iframe window, viewer origin
and `rnl: 1` on replies. This mode needs no popup and shows the interactive canvas
rather than the full editor. The upstream [embedding example](https://github.com/rich-netlist/rnl/blob/main/apps/web/README.md#embedding)
shows the complete handshake. Serve the calling page over HTTP(S), not `file:`.

The filename selects the dialect (`.scs` for Spectre). Text opens have no sibling
include files, and the API has no arbitrary workspace `files` map. Use a
self-contained export, exact public packages via `packages`, or `url` with
reachable dependencies. Public package files are resolved by name/version and
checked against SHA-256 before opening. The whole `open` message is limited to
64 MiB of UTF-8 JSON; it is not a URL-length limit. Check `loaded.errors` and the
drawing when UI access is available before saying that the circuit loaded.

## The desktop viewer

The [desktop viewer](https://github.com/rich-netlist/rnl/tree/main/apps/desktop)
reads local files by their paths, including dependencies. It draws, shows
diagnostics, edits/saves text and offers solving as a preview. Published binaries
are available for Windows x64 and Linux x86_64; use the selected release's notes
for OS/runtime requirements. Windows needs WebView2; Linux packages have a glibc
baseline and WebKitGTK requirements. macOS currently requires a source build.

### Installing and launching the desktop viewer

An agent with local shell access can do this when the user requests it. A request
to install and open the viewer authorizes that workflow; a request only to check
or generate a netlist does not require installing an application.

1. Check for an existing compatible viewer and reuse it. On Windows check the
   registered `RNL Viewer` installation (including a custom install location),
   `%LOCALAPPDATA%\RNL Viewer\bin\rnl-viewer.exe` (in the install root before
   the release after 0.6.4), and any user-specified portable
   executable. Do not upgrade it just to open a file.
2. If installation is needed and authorized, discover the latest non-draft,
   non-prerelease **`viewer-v*`** release and its exact assets from
   [GitHub Releases](https://github.com/rich-netlist/rnl/releases), using the
   [releases API](https://api.github.com/repos/rich-netlist/rnl/releases?per_page=100)
   or `gh release list`, then `gh release view TAG --json tagName,url,assets`.
   Filter the API's `tag_name` (the CLI's `tagName`) by that prefix and compare
   viewer versions, paging through results if needed. GitHub's `?q=viewer-v`
   is a release text search, not a tag-prefix filter, and can omit newer viewers.
   This repository also publishes `spec-*` releases, so an unfiltered "latest
   release" may be the standard, not the application. A version in source or a
   Git tag is not proof of published binaries: if its release is missing, check
   the `viewer-release.yml` workflow and report that status rather than inventing
   download URLs. The [tools page](https://rich-netlist.github.io/rnl/en/tools.html#desktop)
   is the user-facing download entry point.
   Download the OS/architecture-appropriate asset and `SHA256SUMS.txt`, and
   compare the SHA-256 before executing it. An unrequested machine-wide install
   is unnecessary; on Windows prefer the current-user `*-setup.exe`. The
   standalone Windows `.exe` and Linux AppImage are alternatives without an
   installer. Do not bypass an OS security prompt automatically.
3. The Windows NSIS installer supports `/S` for a silent current-user install:

   ```powershell
   # $setupPath is the downloaded, checksum-verified installer.
   $install = Start-Process -FilePath $setupPath -ArgumentList '/S' -WindowStyle Hidden -Wait -PassThru
   if ($install.ExitCode -ne 0) { throw "RNL Viewer installation failed: $($install.ExitCode)" }
   ```

   Its default directory is `%LOCALAPPDATA%\RNL Viewer`. The installer's `/D=`
   option, if needed, must be last and unquoted even when its path contains
   spaces; follow the [upstream installer instructions](https://github.com/rich-netlist/rnl/tree/main/apps/desktop#readme).
   Confirm the installed executable and registered version rather than assuming
   success from the download. The installer can also install a missing WebView2
   runtime. Linux AppImage/deb instructions and prerequisites are in the release
   notes; use an authorized target and the appropriate package for that machine.
4. When asked to show a circuit, start the viewer visibly with the absolute entry
   file as its argument, keeping its dependencies beside it:

   ```powershell
   $installDir = Join-Path $env:LOCALAPPDATA 'RNL Viewer'
   $viewerExe = Join-Path $installDir 'bin\rnl-viewer.exe'
   if (-not (Test-Path -LiteralPath $viewerExe)) {
       $viewerExe = Join-Path $installDir 'rnl-viewer.exe'
   }
   $netlistPath = (Resolve-Path -LiteralPath 'C:\work\circuit\top.scs').Path
   Start-Process -FilePath $viewerExe -ArgumentList ('"{0}"' -f $netlistPath)
   ```

   Use the detected executable path for a custom/portable install. On Linux,
   pass the absolute netlist path to `rnl-viewer` or the selected AppImage in a
   graphical session. Launch on the user's viewing machine, not a remote
   headless EDA server. Fetch an entire remote export directory first if needed.
5. Verify the process/window started and, when UI inspection is available, that
   it loaded the requested file and shows any diagnostics. Distinguish "launched"
   from "drawing verified" when only process checks are possible. Do not invoke
   the repository's installer smoke tests for a normal installation: those tests
   uninstall the application afterward.

## Operating the Viewer for the user

Use the Viewer session showing the user's netlist. If the agent can run JavaScript
in that page, use `window.rnlViewer`. If the agent has only a shell, start the
program with the opt-in `--agent-control` switch. Choose the launch for the
installed program.

| Session | Launch |
| --- | --- |
| Desktop window | `rnl-viewer --agent-control FILE` |
| Desktop Viewer in a browser panel | `rnl-viewer --serve --no-browser --agent-control FILE` |
| Standalone local Viewer in a browser panel | `rnl-viewer-local --no-browser --agent-control FILE` |

Use the [executable for the installation](#the-local-viewer-in-an-agents-browser-panel)
and the absolute path of the netlist. Add `--minimal` to start with the drawing and
floating controls. **M** or **Full Viewer** restores the panels.

For a browser panel, open the one-time address on the first line of stdout and
wait for the page to open. Read the separate `control: URL token=TOKEN` line
from stdout. Pass the token to the client in its `RNL_VIEWER_CONTROL`
environment variable and keep it out of chat and logs. The client also accepts
`--token TOKEN`. Use the control URL from that line as `$CONTROL_URL` in the
following examples.

```sh
rnl-viewer --control "$CONTROL_URL" --list
rnl-viewer --control "$CONTROL_URL" --state
```

Use `rnl-viewer-local --control` for the standalone program. The shell client
prints JSON. For a command with arguments, use `--control URL ID` followed by
`--arg KEY=VALUE` for text or the booleans `true` and `false`, or
`--json KEY=JSON` to pass an exact JSON value, such as a number, array or object.

**Discover commands before running them.** Read `window.rnlViewer.commands()`
or the `result` from `--list`. Use the command ID and its advertised arguments,
and check `enabled` and `agent`. The list reflects the current shell and language.
An entry with `agent: "person"` is for the user to choose in the Viewer.

- **“Solve this.”** Find the enabled `solve` command and call
  `await window.rnlViewer.run("solve")` or `rnl-viewer --control "$CONTROL_URL" solve`.
  Check `state().solve.preview` or `--state` for the solved preview.
- **“Show usages.”** Find `toggle-usages` and read its `checked` flag. If it is
  enabled and unchecked, run its ID, then check the list again to verify the
  overlay is on.

**Wait for the user when a dialog opens.** Reloading or opening a file can ask
whether to discard unsaved edits. A reply with `waiting: true` gives the
dialog's title and text while it is open. Tell the user what the Viewer asks and
let them answer in the Viewer. Once the dialog closes, check
`window.rnlViewer.state()` or `--state` for the outcome before reporting success
or proceeding.

**Use paths within the session's allowed folders.** The desktop window starts
with the files opened by the user and their surrounding folders, folders the
user chooses, and the Viewer's configured PATH folders. Serve mode and the
local Viewer also take explicit startup folders from `--allow`. An agent path
grants no additional access. The shell refuses hidden paths and paths that
resolve outside its allowed folders. If access is needed elsewhere, ask the user
to open the file or choose the specific folder in the Viewer. For output, use an
allowed destination.
If the Viewer reports `exists`, pass `overwrite: true` only when the user has
authorized replacement. See the [agent API](https://github.com/rich-netlist/rnl/blob/main/apps/viewer-ui/README.md#the-agent-api)
for the response formats.

A web app that opens or embeds the Viewer can also use the
[Viewer's postMessage protocol](https://github.com/rich-netlist/rnl/blob/main/apps/web/README.md#running-viewer-commands-over-postmessage).

## The local viewer in an agent's browser panel

An agent app with a browser panel can show a netlist's schematic beside the chat.
The Viewer serves the page on `127.0.0.1`, reads the netlist and its includes from
disk, and can redraw when files change. For a one-off SVG, use `rnl render`.

1. **Get the program.** Use the desktop Viewer released after 0.6.4 on Windows,
   macOS or a Linux desktop. On an older or headless Linux machine, use
   `rnl-viewer-local-VERSION-linux-x86_64.tar.gz`. Check the download against the
   `viewer-v*` release's `SHA256SUMS.txt`.
2. **Start it once in the background**, on the absolute path of the entry file.

   | Installation | Command |
   | --- | --- |
   | Windows NSIS or MSI | `rnl-viewer --serve --no-browser --reload-on-change "C:\work\top.sp"` |
   | macOS from the DMG | `"/Applications/RNL Viewer.app/Contents/MacOS/rnl-viewer" --serve --no-browser --reload-on-change /absolute/path/top.sp` |
   | Debian package | `rnl-viewer --serve --no-browser --reload-on-change /absolute/path/top.sp` |
   | Linux AppImage | `./RNL-Viewer-VERSION-linux-x86_64.AppImage --serve --no-browser --reload-on-change /absolute/path/top.sp` |
   | Standalone Linux package | `rnl-viewer-local --no-browser --reload-on-change /absolute/path/top.sp` |

   Restart the agent app after a Windows install so it sees the new PATH.
   For a portable executable or a Mac app installed elsewhere, substitute the
   actual executable's full path. The desktop binary on Linux still needs
   its system libraries, including WebKitGTK.

   With `--no-browser` it opens no window and prints the address to open,
   `http://127.0.0.1:PORT/__start?t=TOKEN`, which works **once**. From the
   Viewer release after 0.6.4 it is the **first line**, alone, and the text after
   it gives the page's own address and the program's process id; in 0.6.4 and
   before, take the line that matches that pattern, and the process id from the
   way the program was started. `--reload-on-change` (also after 0.6.4) turns on
   the page's File › Reload Changed Files Automatically for that run, without
   saving it: the netlist shown is read again as soon as a file of it changes on
   disk, keeping the level, the zoom and the selection, unless the page has
   changes not saved. Without it, the page notes the change and F5 reads it
   again. Nothing watches the page with `--no-browser`, so the program keeps
   running while the panel is hidden.
3. **Open that address in the browser panel.** The program goes on to
   the page's own address, `http://127.0.0.1:PORT/?shell=local`, and the page
   keeps the key of the session in that tab.
4. **After changing the netlist**, the page reads it again by itself
   (`--reload-on-change`), or reload the same tab (F5) or open the page's own
   address in it. Never open the first address again: it has been used, and says
   so. Keep the program and the page's own address for the rest of the work: do
   not start another program for each look. A tab that was closed, or a new one,
   has no key: start the program again then, and stop the old one.
5. **Stop it when the work is done**, by its process id (or Ctrl-C in its
   terminal), so that programs do not pile up.

The page shows the comments of the netlist too, and an agent can write one from it
([comments.md](comments.md#in-the-viewers)).

A panel that shows pages in an `iframe`, such as VS Code's Simple Browser, shows
nothing: the page may not be framed. The page fits a panel 380 pixels wide and
more; a narrow one shows the drawing and the side panel as two pages, switched at
the bottom.

## The VS Code viewer

Download `RNL-Viewer-<VERSION>-vscode.vsix` from the assets of the matching `viewer-v*` release. Run **Extensions: Install from VSIX…** in VS Code, or substitute the version below and run the command. [GitHub releases](https://github.com/rich-netlist/rnl/releases)

```sh
code --install-extension "RNL-Viewer-<VERSION>-vscode.vsix"
```

If the RNL Viewer extension is installed, an agent or application can open a netlist beside the current editor with the editor's URI handler. Use `vscode://rich-netlist.rnl-viewer/open?file=...` in VS Code, or the corresponding URI scheme of the editor that hosts the extension. Percent-encode the entire absolute path as the `file` value. For example, `/work/circuit/top.sp` becomes `vscode://rich-netlist.rnl-viewer/open?file=%2Fwork%2Fcircuit%2Ftop.sp`.

Use a path on the machine where the workspace extension runs. The file must exist inside the current workspace or be readable under an open viewer's existing grants. The URI only opens the viewer. Later changes saved to the netlist appear in the same tab when automatic reload is enabled.

## Licences

The `rnl` command, the npm package's JavaScript and the viewers are under the MIT licence. The standard packages and the examples are under CC0-1.0, the text of the standard and of the guide under CC-BY-4.0. The npm package holds the metrics of the font Noto Sans SC, copyright 2014-2021 Adobe, and the viewers embed the fonts they draw texts in, Noto Sans SC Regular and Bold: both under the SIL Open Font License 1.1. This package's own terms are in `LICENSE.md`.
