# Checking and drawing RNL files

Choose a checker or renderer for validation, and a viewer when the user wants to explore the circuit interactively. An agent can run the checker, construct a web link, or install and launch the desktop viewer when requested.

| You have | Use | It gives |
| --- | --- | --- |
| a shell on Windows x64, Linux x86_64 or macOS | the `rnl` command, downloaded from a core Release (or built from source) | diagnostics with line numbers, SVG drawings, JSON of the model; the most complete |
| Node 18 or later and a network | the npm package `@rich-netlist/runtime` | the same core as WebAssembly: a Document with diagnostics and an SVG for each level |
| a person with a browser | the web viewer <https://rich-netlist.github.io/rnl/viewer/> | the drawing, the text and the problems list, with nothing to install |
| Windows, Linux or macOS with a desktop session | the [desktop viewer downloads](https://rich-netlist.github.io/rnl/en/tools.html#desktop) | the same page in an app that reads local files, edits/saves text and solves as a preview; an agent can launch it with the netlist path |
| an agent app with a browser panel | the [Viewer in serve mode](#the-local-viewer-in-an-agents-browser-panel) | the same page in the panel, reading the netlist from disk by its path and drawing it again when it changes |
| VS Code `1.90.0` or newer (or a compatible editor) | the [VS Code viewer](#the-vs-code-viewer) | the same page beside the netlist editor from the universal VSIX in the `viewer-v*` release |

The CLI and npm package share a `core-vX.Y.Z` release. The language and Viewer have separate versions. For this guide use [Core 0.7.0](https://github.com/rich-netlist/rnl/releases/tag/core-v0.7.0), [Viewer 0.7.1](https://github.com/rich-netlist/rnl/releases/tag/viewer-v0.7.1) and [RNL 0.4 revision 4](https://github.com/rich-netlist/rnl/blob/spec-0.4-r4/spec/rnl-0.4.md). Check `rnl --version` and the Viewer's **Help › About RNL Viewer** when comparing results.

## Standard package selection

RNL 0.4 section 16.3 lets a tool supply `rnl-std-all`. This explains why a plain netlist may show symbols in the Viewer and lack them in a CLI check.

| Reader | Default | To request the collection |
| --- | --- | --- |
| Desktop, local, web and VS Code viewers | On initially, then the saved preference | **File › Use Standard Package** or the same checkbox in Netlist. **Auto Include** controls library lookup separately. |
| CLI | Off | `rnl check top.sp --include-std`, `rnl solve top.sp --include-std -o solved` or `rnl render top.sp --include-std -o drawings` |
| WebAssembly build and solver requests | Off | Pass `include_std: true` with the request. Keep the same setting when checking, solving and preparing a save. |

- **Precedence.** An entry header's own choice wins. A top-level include can supply a missing package through its header. The first such choice in reading order wins. An include inside a subcircuit fills in only there and below. An explicit version stays in force when the setting is off. An empty inline `@USE-PACKAGE(name="rnl-std-all") {}` keeps the collection disabled even when the setting is on.
- **CLI options.** `--no-std` turns off tool-supplied loading. `--include-std --std-version 0.4` selects a version for that fallback. Explicit references and other packages still apply.
- **Persistence.** Reading, toggling and previewing leave the sources on disk alone. When a tool supplies the collection and writes the entry, it records `@USE-PACKAGE(name="rnl-std-all", version="0.4")` in the entry header. This includes CLI `solve`, `write` and `replace-records` when writing the entry, and Viewer saves or solved copies that include it. Saving an included file alone leaves the entry alone and does not add that reference to the child. A child can still contain its own edits or generated records.

## Preview, apply and save

**F9** solves the current circuit. Use **Solve All Circuits** for the whole netlist. The preview highlights changed RNL lines, including those in included files. Existing source edits and the proposed layout are separate.

- **Apply Solve Result** puts the proposed text into the unsaved buffers and closes the preview. Check the unsaved files, then use **Save** (`Ctrl+S`) to write them. In the web viewer, **Download File** downloads the displayed file, so download each changed file you need.
- Before applying, `Ctrl+S` saves only source edits. **Close Preview** drops the proposed layout. **Save Solved Copy As** (`Ctrl+Shift+S`) saves a separate result. After commenting in a preview, solve again before saving a solved copy. See [comments during preview](comments.md#in-the-viewers).
- If the Viewer reports changed files or later typing, reconcile the edits and solve again. For read-only sources use a separate copy. Check `window.rnlViewer.state().solve.preview` and `window.rnlViewer.state().edits.unsaved` when using [agent control](#operating-the-viewer-for-the-user). `apply-edits` applies editor text. The layout has its own **Apply Solve Result** button.

## Optional inspection overlays

In a core build containing this feature, request shared usage frames and terminal currents:

```sh
rnl render circuit.sp -o drawings --usages semantic --currents
rnl render circuit.sp -o drawings --usages all --usage-roles --currents --overlay-style overlays.json
```

`semantic` shows only usages with no drawing of their own or in descendants; `all`
includes virtual symbols and drawing wrappers. CLI inspection overlays default off, preserving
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
Directions starts off and remembers its state.

For a [comment review](comments.md#reading-a-sketch), Core 0.7.0 supports
`rnl render FILE -o DIR --comments` for all statuses. On `main`, use
`--comment-status open|resolved|all` to enable marks and thread counts and
select a status in one step. For example, `rnl render FILE -o DIR --comment-status open --png`
shows only open threads. Check `rnl --help` for the option before using it.

## Reading the standard source

The full normative Markdown is `spec/rnl-0.4.md` in the RNL repository. Read that
file directly when a checkout is available. For a standalone skill installation,
fetch [the raw English text](https://raw.githubusercontent.com/rich-netlist/rnl/spec-0.4-r4/spec/rnl-0.4.md)
or [its Chinese translation](https://raw.githubusercontent.com/rich-netlist/rnl/spec-0.4-r4/spec/rnl-0.4.zh.md).
English prevails. These are the complete texts assembled from `spec/0.4/en/` and
`spec/0.4/zh/`; the bundled `language.md` is only a short guide. Search the full
text for the relevant section or keyword, then read it in context.

If raw.githubusercontent.com is unavailable, GitHub's contents API can return
the Markdown directly, without reading an HTML page:

```sh
gh api 'repos/rich-netlist/rnl/contents/spec/rnl-0.4.md?ref=spec-0.4-r4' -H 'Accept: application/vnd.github.raw+json'
```

For a different revision, replace `spec-0.4-r4` with that tag/commit in the raw URL or
API request, and use matching word-list/package sources. Do not silently switch
a task pinned to an older revision to the latest standard. Do not keep another
manually maintained full-standard copy in this skill.

## The `rnl` command

For a saved review on `main`, use
`rnl comments FILE --summary --with-marks --with-context --json-out review.json`.
For the ordinary records use `rnl comments FILE --json-out records.json`.
See [review bundles](comments.md#review-bundles) for the fields, output protection
and the equivalent `commentSummary` options in the runtime. Core 0.7.0 can
print `rnl comments FILE --summary --json` to stdout.

### Format 3 manifests

Use Core 0.7.0 or later for these commands. Check `rnl --version` first.
For a design supplied as a library, keep its manifest as the input so that
relative includes, packages, subcircuit variants and symbols resolve in context.
See the [Format 3 specification and migration examples](https://github.com/rich-netlist/rnl/blob/main/docs/manifest-format-3.md).
Read existing Format 1 and Format 2 inputs as supplied. Generate Format 3 for new exports.

```sh
rnl check --offline --manifest analog.rnl.json
rnl view --manifest analog.rnl.json --entry tb/top.sp
rnl render --manifest analog.rnl.json --entry tb/top.sp --flylines -o drawings
rnl solve --manifest demo.zip -o solved
```

- Select a logical path from `files` with `--entry`. Otherwise the CLI uses
  `entries[0]`. Repeat `--manifest` to apply Format 3 patches in order.
- Network access defaults to off. Use `--offline` to forbid it explicitly.
  Only for an authorized HTTPS source, use `--allow-network` instead, for example
  `rnl check --allow-network --manifest https://example.org/analog.rnl.json`.
  Inspect the URL and any declared dependencies before requesting access.
- For a project ZIP, pass the archive directly. Write solved files to a new
  directory. For local files on disk, use `--with-comments` to copy matching
  companion comment files.
  For each file, a manifest format selects its parser. An explicit CLI
  `--format PATH=rnl` additionally registers the file as a package.

### Download a ready-to-run CLI

These links select Core 0.7.0. Check the archive and the checksum file from the same release. The archives contain the executable, MIT, CC0 and OFL licences
and a font-metrics copyright notice. They need no Rust installation.

| Platform | Archive |
| --- | --- |
| Windows x64 | [rnl-x86_64-pc-windows-msvc.zip](https://github.com/rich-netlist/rnl/releases/download/core-v0.7.0/rnl-x86_64-pc-windows-msvc.zip) |
| Linux x86_64, static musl | [rnl-x86_64-unknown-linux-musl.tar.gz](https://github.com/rich-netlist/rnl/releases/download/core-v0.7.0/rnl-x86_64-unknown-linux-musl.tar.gz) |
| macOS Apple Silicon | [rnl-aarch64-apple-darwin.tar.gz](https://github.com/rich-netlist/rnl/releases/download/core-v0.7.0/rnl-aarch64-apple-darwin.tar.gz) |
| macOS Intel | [rnl-x86_64-apple-darwin.tar.gz](https://github.com/rich-netlist/rnl/releases/download/core-v0.7.0/rnl-x86_64-apple-darwin.tar.gz) |

Windows PowerShell, in an empty download directory (the C runtime is statically linked):

```powershell
$base = 'https://github.com/rich-netlist/rnl/releases/download/core-v0.7.0'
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
base=https://github.com/rich-netlist/rnl/releases/download/core-v0.7.0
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
downloads may require the quarantine removal above. Verify SHA256 before running. To select another published core, change the tag in both URLs. Linux arm64 currently needs a source build.

**Checking for CLI updates and `PATH`:** compare local `rnl --version` against `https://api.github.com/repos/rich-netlist/rnl/releases/latest` (which targets the latest non-prerelease `core-v*` release) or `gh release list --repo rich-netlist/rnl` filtered to `core-v*`. Replace the executable only after verifying `SHA256SUMS.txt` and confirming authorization. The CLI archives are standalone and do not modify `PATH`; invoke `rnl` by full path or place it in a directory already on `PATH` (for example `~/.local/bin` on Linux/macOS or `%USERPROFILE%\.local\bin` on Windows).

### Build from source

With Rust 1.89 or later, for Core 0.7.0:

```bash
git clone --branch core-v0.7.0 --depth 1 https://github.com/rich-netlist/rnl
cd rnl
cargo build --locked --release -p rnl-cli       # writes target/release/rnl
target/release/rnl check my.sp
```

The commands (`rnl --help` has the full text):

```text
rnl check FILE [options]          print the diagnostics; exit 1 on errors or violations
rnl render FILE -o DIR [options]  write one SVG (or --png) per drawing level (use --level TITLE for one level)
rnl view FILE [options]           print the Document a viewer shows, as JSON
rnl dump FILE [options]           print the effective model and diagnostics as JSON
rnl catalog [options]             print the symbols, definitions and sets of the packages, as JSON
rnl strip-generated FILE -o OUT   write FILE without its type="generated" records
rnl replace-records FILE --level TITLE --records RECORDS -o DIR
                                  replace a level’s drawing records in a copy, keeping comments
rnl problem | solve | snapshot | write | ...   what a solver reads, solving, the editor interface
```

FILE is a SPICE netlist, a Spectre netlist (`.scs`) or a package file (`.rnl`). A `.comment.rnl` file containing a host include and comment records is a netlist. Options worth knowing: `--package-dir DIR` looks for packages in DIR as well (repeatable), `--path DIR` looks for packages and included files there, `--dialect spice|spectre` instead of guessing from the file, and [`--include-std`](#standard-package-selection) matches the Viewer’s initial package setting.

`rnl check` prints one line per diagnostic, `error`, `violation`, `warning` or `hint`, with the file and line and its kind (a number and a short name), and ends with a count. It exits with 1 only when there are errors or violations; read the warnings as well. For the example in `SKILL.md`:

```text
hint ota5t.sp:4: RNL9404 unplaced-objects: ota5t: 15 objects have no position and are left to a solver; they are not drawn: #M1, #M2, #M5, %g0, %l, %l, %l, %l, %l, a usage of $IO_PORT, a usage of $IO_PORT, a usage of $IO_PORT, …
status ota5t: 15 without a position; constraints: 34 unsolved
0 errors, 0 violations, 0 warnings, 1 hint
```

The hint is expected for a file without positions. `render` draws only what has coordinates: solve the file first (`rnl solve`, below), then render the solved file, as in [good-drawings.md](good-drawings.md#check-solve-and-look). `rnl catalog` lists bundled packages. The [package reference](packages.md) also covers compatible public packages from the project lock. Supply their folders with `--path DIR` to include them in a catalog.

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

`rnl solve FILE -o DIR` places what has no position and writes the answer back as `type="generated"` records, in files under DIR. A time limit can change the result between runs. Inspect the drawing before keeping it. The next solve replaces those records as a whole; to keep part of a result, copy it into a record of your own ([good-drawings.md](good-drawings.md#fine-tuning-a-solved-drawing)).

Core 0.6.6 and later check the `circuit` field of generated records. A circuit mismatch skips the outdated layout and gives a hint. Inspect that layout with `rnl view FILE --ignore-circuit` or **Solve › Use Outdated Layouts**. A solver-input hash mismatch alone leaves the layout visible. Re-solve to update old checks (`sig2` replaces `sig1`). Remove the obsolete `layout` key from solver settings.

The solver's settings go in `--solver-config` as named parameters, such as `--solver-config 'limit="time",seconds=30'` (in Windows PowerShell 5.1, escape the inner double quotes because single-quoted arguments lose unescaped double quotes when passed to native programs: `--solver-config 'limit=\"time\",seconds=30'`), in a `@SOLVER-CONFIG(...)` statement of the file, or in the viewer under Solve > Settings; `rnl solver-defaults` lists them with their defaults. Two of them change how the default layout ranks the drawings it makes: `lines_order`, the order of what it compares after the rules (such as `crossings_and_bends`, `length`, `symbol_lines` and `area`; an item left out does not count), and `virtual_weight`, from 0 to 1 (0.5 by default), what a row or column counts when only virtual parts take it: the objects that are not in the netlist, such as supply and ground symbols and port tags; one that an instance of the netlist or a bundle takes counts 1.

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
npm install --save-exact @rich-netlist/runtime@0.7.0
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
const failed = document.diagnostics.some(d => d.severity === "error" || d.severity === "violation");
process.exitCode = failed || document.failed ? 1 : 0;
```

`build` takes `files`, the texts of the workspace by path, with the entry among them: put the files a netlist includes there too, under the paths it includes them by. `core.catalog({ catalog: {} })` lists the symbols, definitions and sets of the packages; `core.snapshot(...)` gives the model by ids an editor can write back. The package bundles the standard packages of the series 0.4, so a netlist that names them needs no package files. Its README, with the requests and the settings a Vite frontend needs: <https://github.com/rich-netlist/rnl/tree/main/packages/runtime#readme>.

To persist a tool-supplied standard package on an explicit save, call `await core.prepareSave(request)` on the edited entry and its dependencies with `include_std: true`. It returns the prepared text in memory. Preserve the original disk snapshot for conflict checks. Use the entry as the root even when displaying an included file.

## The web viewer

<https://rich-netlist.github.io/rnl/viewer/> is a static page with the core as WebAssembly; nothing you open is sent anywhere. A person opens a file with File › Open File..., drops files or a folder on the page, pastes with File › Load from Clipboard (Ctrl+Shift+V), or gives an address: `?url=ADDRESS` in the page's address opens a netlist on a web server, with the files it includes fetched relative to it, when the server allows it (CORS). It draws each level, lists the problems under the text (click one to see its line), and edits the text: Edit › Edit Text (`Ctrl+Q`), then Apply and Exit Editing (`Ctrl+Enter`) or Discard and Exit Editing (`Ctrl+Shift+Backspace`); Download File (`Ctrl+S`) downloads the file shown. Its samples are the conformance corpus, such as <https://rich-netlist.github.io/rnl/viewer/?url=samples/cases/03-five-transistor-ota.sp>.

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
diagnostics and supports [preview, apply and save](#preview-apply-and-save).
Check the [Viewer release notes](https://github.com/rich-netlist/rnl/releases/tag/viewer-v0.7.1) for the exact asset names and runtime requirements.

- Windows x64 offers a current-user installer, an MSI, a portable executable and a ZIP with public packages. The desktop app requires WebView2.
- Linux x86_64 desktop builds use WebKitGTK 4.1 and an Ubuntu 22.04-compatible glibc. Choose an AppImage with or without public packages, or a Debian package with a separate public-package add-on.
- macOS 13 or newer offers Apple Silicon and Intel disk images with or without public packages. The builds are ad-hoc signed and unnotarized.
- Older or headless Linux x86_64 systems (kernel 3.2 or newer) can use the standalone local viewer with a browser. The three archives contain the program alone, the program with public packages, or both plus Firefox ESR.

**Format 2 libraries.** Open `rnl.lib.json`, `<name>.rnl.lib.json` or `rnl-library.json`. For other manifest names try **All files** or **File › Open Library Folder**. An edit to a unit belongs to its netlist.

**Shortcuts.** `Ctrl+O` opens a file, `F5` reloads it (and solves again during a preview), `Ctrl+Q` edits text, `Ctrl+Enter` applies edits and exits, and `Ctrl+Shift+Backspace` discards pending edits and exits. Already applied edits stay in memory. `Ctrl+E` or `Backspace` goes to the parent level. `M` switches Minimal Mode. `8` opens Comments. Use `C` for the selection, `R` for a rectangle, `A` for an arrow, `P` for a point, `B` for the sketch pen, `X` for the sketch eraser, and `Delete` on an open comment card to delete it.

### Installing and launching the desktop viewer

An agent with local shell access can do this when the user requests it. A request
to install and open the viewer authorizes that workflow; a request only to check
or generate a netlist does not require installing an application.

1. Check for an existing compatible viewer and reuse it. On Windows check the
   registered `RNL Viewer` installation (including a custom install location),
   `%LOCALAPPDATA%\RNL Viewer\bin\rnl-viewer.exe` (in the install root before
   0.6.5), and any user-specified portable executable. **Never run bare
   `rnl-viewer --version` or `rnl-viewer --help` directly**: releases up through
   0.6.6 treat them as a GUI launch, open a desktop window, and block without
   printing stdout on Windows. Check the version with
   `rnl-viewer --serve --version` (on 0.6.5+) or, on Windows PowerShell,
   `(Get-Item $exe).VersionInfo.FileVersion`. Do not upgrade a compatible viewer
   just to open a file; do upgrade when the installed version is older than the
   minimum required for the requested mode (for example, 0.6.6 for `--panel-push`
   or 0.6.5 for `--serve`).
2. If installation is needed and authorized, discover the latest non-draft,
   non-prerelease **`viewer-v*`** release and its exact assets from
   [GitHub Releases](https://github.com/rich-netlist/rnl/releases), using the
   [releases API](https://api.github.com/repos/rich-netlist/rnl/releases?per_page=100)
   or `gh release list`, then `gh release view TAG --json tagName,url,assets`.
   Filter the API's `tag_name` (the CLI's `tagName`) by that prefix and compare
   viewer versions, paging through results if needed. GitHub's `?q=viewer-v`
   is a release text search, not a tag-prefix filter, and can omit newer viewers.
   The repository also publishes `core-v*` and `spec-*`. Its unfiltered Latest
   link targets the core. Verify the Viewer assets on the selected release.
   If the release is missing, check
   the `viewer-release.yml` workflow and report that status rather than inventing
   download URLs. The [tools page](https://rich-netlist.github.io/rnl/en/tools.html#desktop)
   is the user-facing download entry point.
   Download the OS/architecture-appropriate asset and `SHA256SUMS.txt`, and
   compare the SHA-256 before executing it. An unrequested machine-wide install
   is unnecessary; on Windows prefer the current-user `*-setup.exe`. The
   standalone Windows `.exe` and Linux AppImage need no installer, and macOS
   ships as Apple Silicon and Intel `.dmg` disk images. Do not bypass an OS
   security prompt automatically.
3. **Choose between a full install and the cached helper.** Use the installers below
   (NSIS/MSI on Windows, `.dmg` on macOS, `.deb` on Linux) when the user wants the
   desktop app with shortcuts, file associations, and (on Windows/Debian)
   `rnl-viewer` added to `PATH`. If the user only needs the sidebar panel on
   Windows x64 or Linux x64 and Node 18+ is available,
   `node <skill-dir>/scripts/panel.mjs install` (or `--install` on `push`) instead
   downloads and SHA-256-verifies the portable archive into the user cache
   (`%LOCALAPPDATA%\rnl\cache` on Windows, `~/.cache/rnl` on Linux) without running
   an installer or modifying `PATH`.

   When downloading manually with `gh` available, `gh release download viewer-v<VER> --repo rich-netlist/rnl -p <ASSET> -p SHA256SUMS.txt -D <DIR> --clobber`
   is typically faster and more reliable than single-stream `curl`.

   - **Windows (NSIS silent current-user install):**

     ```powershell
     # $setupPath is the downloaded, SHA-256-verified installer.
     $install = Start-Process -FilePath $setupPath -ArgumentList '/S' -WindowStyle Hidden -Wait -PassThru
     if ($install.ExitCode -ne 0) { throw "RNL Viewer installation failed: $($install.ExitCode)" }
     ```

     Its default directory is `%LOCALAPPDATA%\RNL Viewer` (and must not contain `;`).
     The installer's `/D=` option, if needed, must be last and unquoted even when
     its path contains spaces; follow the
     [upstream installer instructions](https://github.com/rich-netlist/rnl/tree/main/apps/desktop#readme).
     **`PATH` is updated automatically:** both the NSIS and MSI installers place
     `rnl-viewer.exe` in `<installDir>\bin`, add that directory to the current
     user's `PATH`, broadcast `WM_SETTINGCHANGE`, and remove it on uninstall (the
     MSI's **PATH Environment Variable** feature can be turned off in Custom
     Setup). Do **not** run `setx` or edit the registry `PATH` manually after the
     installer. Already-open shells and agent sessions do not see the new `PATH`
     until restarted; to run the viewer immediately in the current session, call
     the full path `"$env:LOCALAPPDATA\RNL Viewer\bin\rnl-viewer.exe"` (or refresh
     only the current PowerShell process with
     `$env:Path = [Environment]::GetEnvironmentVariable('Path','Machine') + ';' + [Environment]::GetEnvironmentVariable('Path','User')`).
     Confirm the installed executable and version rather than assuming success from
     the download. The installer can also install a missing WebView2 runtime.
   - **Windows portable ZIP / standalone `.exe`:** unpack the verified ZIP (keeping
     `public-packages/` beside the `.exe`). It does not modify `PATH`; call it by
     full path or set `RNL_VIEWER` for `scripts/panel.mjs`.
   - **Linux x86_64:**
     - **Standalone local viewer (no WebKitGTK or root; works for sidebar panels and older/headless Linux):**
       verify `rnl-viewer-local-<VER>-linux-x86_64-with-packages.tar.gz` with
       `sha256sum --check -`, then run `tar -xzf` (keep `public-packages/` beside
       `rnl-viewer-local`). It does not modify `PATH`; call it by full path or set
       `RNL_VIEWER`.
     - **Desktop AppImage:** verify SHA-256, run `chmod +x RNL-Viewer-<VER>-with-packages-linux-x86_64.AppImage`
       (add `--appimage-extract-and-run` without FUSE). Does not modify `PATH`.
     - **Debian / Ubuntu:** verify SHA-256, then run
       `sudo apt install ./RNL-Viewer-<VER>-linux-x86_64.deb` (and optionally
       `sudo apt install ./RNL-Viewer-<VER>-linux-public-packages.deb`), which
       installs `rnl-viewer` on the system `PATH`.
   - **macOS (Apple Silicon `arm64` / Intel `x86_64`):** verify the `.dmg` with
     `shasum -a 256 -c -`, attach it (`hdiutil attach <DMG>`), copy
     `RNL Viewer.app` to `/Applications` (or ask the user to drag it there), and
     detach the volume. It does not modify `PATH`; invoke
     `"/Applications/RNL Viewer.app/Contents/MacOS/rnl-viewer"` by full path. The
     app is ad-hoc signed and unnotarized: if macOS blocks the first launch of a
     verified download, ask the user to choose **Open Anyway** in **System Settings
     › Privacy & Security** or authorize running
     `xattr -dr com.apple.quarantine "/Applications/RNL Viewer.app"`.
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
   graphical session. On macOS, launch `open -a "/Applications/RNL Viewer.app" /absolute/path/top.sp`
   or run `"/Applications/RNL Viewer.app/Contents/MacOS/rnl-viewer" /absolute/path/top.sp`.
   Launch on the user's viewing machine, not a remote
   headless EDA server. Fetch an entire remote export directory first if needed.
5. Verify the process/window started and, when UI inspection is available, that
   it loaded the requested file and shows any diagnostics. Distinguish "launched"
   from "drawing verified" when only process checks are possible. Do not invoke
   the repository's installer smoke tests for a normal installation: those tests
   uninstall the application afterward.

## Operating the Viewer for the user

Use the session showing the user's netlist. If you can run JavaScript in that
page, use `window.rnlViewer`. With only a shell, connect to the existing window
when possible or launch a session with control enabled.

### Export a drawing with or without comments

Viewer 0.7.1 omits comments by default. On `main`, Desktop, Web, Local and Panel
use the core for SVG and PNG comment overlays. The menu and `export-svg` /
`export-png` follow **Show comments**, the thread status filter and visible
color layers by default. Floating cards and unposted drafts stay out of the image.

- To omit comment overlays, pass `comments: false` alone (`--json comments=false`).
- To include comments while the switch is off, pass `comments: true`. The status
  and color filters still apply.
- To inspect a specific record, use its ID from `list-comments` as `thread`.
  Add `crop: "context"` to focus on its anchor and marks. For a whole color
  layer use `layer` instead. These explicit selectors override the view filters.
  See [comment export options](comments.md#sketches-and-agent-inspection).

### Connect to an existing desktop window

**Check the version first.** Viewer 0.7.1 supports [control at launch](#launch-with-control-enabled).
The **File › Connect Agent…** menu, `/control/health` and Bearer authentication
are in source builds from `main` for the next release after 0.7.1. Only the
native desktop window offers the menu. A normal launch leaves the bridge off.

1. Ask the user to choose **File › Connect Agent…** and click **Start Bridge**
   if the bridge is off. If the status bar already shows `Agent: <PORT>` with
   a green dot, they can click it to manage the bridge. In minimal mode,
   press **M** first.
2. Obtain the loopback URL and key through a trusted private channel.
   **Copy CLI Command** and **Copy Agent Prompt** both include the access key,
   even when hidden. Keep the key out of chat, logs and shell history.
3. Ask the user to close **Connect Agent** after copying. While it is open,
   interactive commands return `reason: "busy"`. You can still use `--state`,
   `--list` and the health endpoint. The private dialog always reports
   `state().dialog.text` as `""`. The command list marks `connect-agent` as
   `agent: "person"`. Trying to run it returns `reason: "refused"`.

After **Rotate Key**, use the new key with the same URL. The old key gets
HTTP 403 and cached answers are cleared. **Stop Bridge** or closing the window
releases the port. Request fresh connection details after a restart.

### Launch with control enabled

| Session | Launch |
| --- | --- |
| Desktop window | `rnl-viewer --agent-control [FILE]` |
| Desktop Viewer in a browser panel | `rnl-viewer --serve --no-browser --agent-control FILE` |
| Standalone local Viewer in a browser panel | `rnl-viewer-local --no-browser --agent-control FILE` |

Use the [executable for the installation](#the-local-viewer-in-an-agents-browser-panel)
and the absolute path of the netlist. Add `--minimal` to start with the drawing and
floating controls. **M** or **Full Viewer** restores the panels.

For a browser panel, open the one-time address on the first line of stdout and
wait for the page to open. By default, capture the separate private line
`control: http://127.0.0.1:<PORT>/control token=<TOKEN>` from stdout. On
`main`, Local and `--serve` can write a [session file](#save-a-viewer-session)
instead of printing this line.

### Save a Viewer session

Use the helper and Viewer from `main` for the workflows below. Check
`node scripts/panel.mjs --help` from the skill directory and confirm that
`list-comments` advertises `withMarks` and `withContext`. An older helper
may lack `session`, `review` and `sync`. Viewer 0.7.1 lacks the extended
review and reload receipts. On that release use the original Panel
[`push`, `exec` and `pull`](#ephemeral-panel-mode-shellpanel-default)
or the [native control client](#query-the-session-and-run-commands).

Set `SESSION` to a file path in an existing private directory outside the
project and any served site. It contains a credential. Use a separate path per
session, restrict access to your account and keep the contents out of logs
and chat. The writers request mode `0600` on Unix. Choose one launch method.

| Viewer | Command |
| --- | --- |
| Local | `rnl-viewer-local --agent-control --session-file "$SESSION" amp.sp` |
| Desktop in serve mode | `rnl-viewer --serve --agent-control --session-file "$SESSION" amp.sp` |
| Existing native desktop bridge | `node scripts/panel.mjs session save --session-file "$SESSION" --url "$CONTROL_URL" --check` |
| New sidebar Panel | `node scripts/panel.mjs push --session-file "$SESSION" --open-browser amp.sp` |

- **Local or serve mode** writes a `control` record, rejects a path inside
  `--site DIR` and omits the control token from stdout. With `--no-browser`,
  still open the private one-time page address. On orderly shutdown the
  server removes the record only if its kind, port and token still match.
- **Existing control bridge** (Desktop or Local). Set `CONTROL_URL` to the
  loopback address ending in `/control`. Pass `--url "$CONTROL_URL"`
  or `--port P`. Put the token in `RNL_CONTROL_TOKEN` or name another
  environment variable with `--token-env VAR`. The helper rejects `--token`
  on the command line. `--check` queries health before saving. Check
  `ready` before issuing commands. Save again after a key rotation.
- **Panel** writes a `panel` record and prints a redacted ready message.
  Without `--open-browser`, open the private `url` from the file in the
  agent's browser panel while the push waits. Wait for the final receipt.
  Use `sync` to reuse the session. `push --session-file` names an output.
  Remove helper-created files yourself when finished.

### Review and refresh a live session

Run these examples from the skill directory. Pass `--session-file PATH`
or set `RNL_VIEWER_SESSION` to the path for discovery. The helper also
accepts an existing two-line Panel `--url-file PATH`. For a one-off control
request use `--control-url URL` with the token environment variable above.

```sh
node scripts/panel.mjs session status --session-file "$SESSION"
node scripts/panel.mjs exec --session-file "$SESSION" list-comments --arg withMarks=true --arg withContext=true
node scripts/panel.mjs review --session-file "$SESSION" --json-out review.json
```

1. **Identify the target.** Status checks `/control/health` for control.
   For Panel it only validates connection details. Use `exec state` to
   confirm the open file and circuit. On both transports `exec` converts
   `true` and `false` for the two review flags to booleans. Control requests
   default to 120 seconds including HTTP 202 result polling. Set
   `--timeout SEC` to change the per-request timeout. Panel `review` and
   `sync` default to 60 seconds per bridge call.
2. **Collect the displayed level.** `review` requests both [bundle details](comments.md#review-bundles)
   by default. Use `--no-marks` or `--no-context` to omit either. Filter by
   `--id`, `--source` or `--layer`. Omit both `--offset` and `--limit` to join
   all pages. Either option requests a single page. The helper advances by
   the count returned, rejecting changes in level, host, total or
   `revision.document_sha256` when available. Without context there is no
   revision check. Control retries HTTP 429 `too-fast` up to five times,
   waiting 250 ms between attempts.
3. **Keep the output separate.** By default the bundle goes to stdout.
   `--json-out FILE` writes it atomically and prints a receipt including
   `total`, `returned`, `path` and `bytes`. The helper checks for collisions
   with the session, pull output and known source paths. For Panel only,
   `--pull-out FILE` first writes pending changes for one file. Use
   `--keep` to retain pending state or `--force` only for an intentional
   overwrite despite a disk conflict. A later review failure does not undo
   that pull.
4. **Refresh after saving.** For Panel, use
   `node scripts/panel.mjs sync --session-file "$SESSION" amp.sp` or replace
   the filename with `--manifest design.json --entry amp.sp`. Success requires
   `reloaded: true` and a nonnegative integer `rev`. If `persisted: false`,
   the view refreshed but IndexedDB did not save the snapshot. For control,
   use `node scripts/panel.mjs sync --session-file "$SESSION"`. It checks
   the current file, runs `reload` and verifies an active circuit with no
   open dialog. An optional filename must match the current entry.

`sync` retries only `busy` and `timeout` (defaults `--retries 2`,
`--retry-delay 400` in milliseconds). On `pending-comments`, save the
pending work first. On `stale`, recheck the active session and revision.
Check the exit status and JSON `ok` before using a result. The helper
exits with 0 on success for `session`, `review` and `sync`. It returns 1 for
bridge errors such as `timeout` or `stale` and 2 for argument errors.

### Query the session and run commands

Use the full URL ending in `/control` as `$CONTROL_URL` below. Prefer setting
`RNL_VIEWER_CONTROL` in the client process's environment. The alternative
`--token TOKEN` can expose the key in command arguments and shell history.

```sh
rnl-viewer --control "$CONTROL_URL" --list
rnl-viewer --control "$CONTROL_URL" --state
```

Use `rnl-viewer-local --control` for the standalone program. The shell client
prints JSON. For a command with arguments, use `--control URL ID` followed by
`--arg KEY=VALUE` for text or the booleans `true` and `false`, or
`--json KEY=JSON` to pass an exact JSON value, such as a number, array or object.

For direct HTTP, send `X-RNL-Control: <TOKEN>` with every request. Builds from
`main` also accept `Authorization: Bearer <TOKEN>` and support an authenticated
`GET /control/health` to read `ready` without queuing a command. Send JSON to
`POST /control` with `Content-Type: application/json` (required, HTTP 415 if
missing). On HTTP 202, use `GET /control/result?id=<ID>` to retrieve the answer
instead of sending the command again. The CLI handles this automatically.

**Discover commands before running them.** Read `window.rnlViewer.commands()`
or the `result` from `--list`. Use the command ID and its advertised arguments,
and check `enabled` and `agent`. The list reflects the current shell and language.
An entry with `agent: "person"` is for the user to choose in the Viewer.

- **“Solve this.”** Find the enabled `solve` command and call
  `await window.rnlViewer.run("solve")` or `rnl-viewer --control "$CONTROL_URL" solve`.
  Check `state().solve.preview` or `--state` for the solved preview.
- **Standard package.** Read `window.rnlViewer.state().settings["include-std"]`.
  To request a specific value, use `await window.rnlViewer.run("set-setting", { key: "include-std", value: true })`
  or `rnl-viewer --control "$CONTROL_URL" set-setting --arg key=include-std --arg value=true`.
  `toggle-include-std` flips the current value. A preview can prompt before
  changing this setting. Check the state again after the dialog closes.
- **“Show usages.”** Find `toggle-usages` and read its `checked` flag. If it is
  enabled and unchecked, run its ID, then check the list again to verify the
  overlay is on.
- **Camera and viewport (from Viewer 0.6.6).** Read `window.rnlViewer.state().view` (scene units,
  y up: `{ center: [x, y], bounds: [x0, y0, x1, y1], zoom, fitZoom, minZoom, maxZoom, units: "scene" }`,
  or `null` when nothing is drawn). Call `focus` (`{ name, kind?, padding?, zoom?, factor? }`)
  to frame a placed object or usage/group on the current circuit without
  changing `selected` (`padding` in CSS pixels; `zoom` and `factor` are mutually
  exclusive and `> 0`), `set-view` (`{ center?, bounds?, padding?, zoom?, factor? }`,
  where `bounds` is `[x0, y0, x1, y1]` and mutually exclusive with `center`,
  `zoom` and `factor`), or `fit` (resets to the full level; returns `null`).
- **Deleting comments (from Viewer 0.6.6).** Call `delete-comment` (`{ id, source? }`) to remove one
  persisted comment on the current level together with its same-file reply chain
  without prompting (pass `source` when multiple files share an `id`; returns
  `{ id, path, replies }`, where `replies` counts the deleted replies), or
  `clear-comments` (`{ source?, layer?, status? }`, where `status` is `"open"`
  or `"resolved"` and `"default"` matches records without a layer) to remove all
  matching persisted comments and their same-file reply chains and return
  `{ level, deleted, replies, skipped, remaining }` (idempotent when none match).
  When `layer` or `status` is set, `clear-comments` checks all levels of the open
  document before starting and refuses with `invalid-args` (deleting nothing) if
  any matching record has a same-file reply outside the current level's filtered
  set (including a reply on another level); it also rechecks before each write
  and does not retry a write if the file changes on disk (if an external change
  interrupts a batch mid-way, the error message includes how many comments were
  deleted). `comment-selection` shares the same comment write lock and returns
  `busy` while another comment write or clear is in progress; `delete-comment`
  and `clear-comments` also return `busy` while a sketch draft is being edited or
  saved.

**Wait for the user when a dialog opens.** Reloading or opening a file can ask
whether to discard unsaved edits. A reply with `waiting: true` gives the
dialog's title and any non-private text while it is open. Tell the user what the Viewer asks and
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

An agent app with a browser panel can show a netlist's schematic beside the chat
using a loopback server on `127.0.0.1`. For a one-off image, use `rnl render`.

**Which mode to pick (default rule):**

- **Default: use ephemeral panel mode (`?shell=panel`)** (`--panel-push` / `--panel-exec` / `--panel-pull`, **Viewer 0.6.6 or later**). Always start here when you are unsure whether the agent host reaps background processes between turns, when the user only needs to view/review/sketch in the panel, or when the netlist lives inside a dot-prefixed scratch or worktree folder (such as `.claude/` or a hidden session directory, which `--serve` rejects with HTTP 403).
- **Alternative: use long-lived serve mode (`?shell=local`)** (`--serve --no-browser --reload-on-change`, Viewer 0.6.5 or later) **only** when the host is confirmed to keep background processes alive across turns, the file is outside any dot-prefixed hidden folder, and you want automatic reload on every disk save.

**Before launching — check or install the binary safely:**

If no compatible viewer is installed (`>= 0.6.6` for `?shell=panel`, `>= 0.6.5` for `--serve`), ask for authorization first, then either run `node <skill-dir>/scripts/panel.mjs push --install ...` (Windows x64 / Linux x64, caches a portable archive without changing `PATH`) or follow [Installing and launching the desktop viewer](#installing-and-launching-the-desktop-viewer) (required when Node 18+ is unavailable, on macOS, or when the user wants the full desktop app with `rnl-viewer` on `PATH`). Note that Linux x86_64 can also use the standalone `rnl-viewer-local` package instead of the full desktop app.

| Installation | Prefix for `--panel-*` / serve commands |
| --- | --- |
| Windows NSIS or MSI | `rnl-viewer --serve` (`%LOCALAPPDATA%\RNL Viewer\bin\rnl-viewer.exe`) |
| Windows portable ZIP | `"C:\path\to\RNL-Viewer-VERSION-windows-x64.exe" --serve` |
| macOS from the DMG | `"/Applications/RNL Viewer.app/Contents/MacOS/rnl-viewer" --serve` |
| Debian package | `rnl-viewer --serve` |
| Linux AppImage | `./RNL-Viewer-VERSION-linux-x86_64.AppImage --serve` |
| Standalone Linux package | `rnl-viewer-local` (omit `--serve`) |

- **Never run bare `rnl-viewer --version` or `rnl-viewer --help`**: releases up through 0.6.6 open a GUI window and hang without printing stdout on Windows. Check the version with `rnl-viewer --serve --version` (in PowerShell, pipe it so PowerShell waits for and captures the GUI-subsystem stdout: `(& $exe --serve --version | Out-String).Trim()`, or read `(Get-Item $exe).VersionInfo.FileVersion`; `0.6.4` and earlier lack `--serve` and `--panel-push`).
- The Windows NSIS and MSI installers automatically add `<installDir>\bin` to the current user's `PATH` (do not run `setx` manually); restart the agent app to pick it up globally, or call the absolute path `"%LOCALAPPDATA%\RNL Viewer\bin\rnl-viewer.exe"` (or refresh `$env:Path` in the current PowerShell process) right away. Portable archives, AppImages, macOS `.app` and `rnl-viewer-local` do not edit `PATH`—call them by full path or set `RNL_VIEWER`. When downloading release assets, prefer `gh release download` (with `SHA256SUMS.txt` verification) if `gh` is available; if a download is very slow or repeatedly reset on the user's network, inform the user rather than improvising an `iframe` wrapper (which cannot frame the loopback viewer).

### Ephemeral panel mode (`?shell=panel`, default)

**Recommended (Node 18 or later): use the bundled [`../scripts/panel.mjs`](../scripts/panel.mjs) helper.** It has no dependencies and no compiled binaries—it locates an installed or cached Viewer (`>= 0.6.6`, reading Windows `FileVersion` first so it never launches a GUI), optionally downloads and SHA-256-verifies a portable Windows x64 ZIP or Linux x64 `.tar.gz` into the user cache when `--install` is passed (once authorized; on macOS it prints the DMG URL, `SHA256SUMS.txt` and quarantine command), bypasses proxies for `127.0.0.1` / `localhost`, captures Windows GUI-subsystem stdout cleanly, promotes known numeric/array `--arg` keys (`zoom`, `factor`, `padding`, `offset`, `limit`, `center`, `bounds`, `width`, `height`, `scale`) to `--json`, and forwards the session key via `RNL_PANEL_KEY` rather than argv:

```sh
# 0. Check whether a compatible Viewer (>= 0.6.6) is already installed (prints JSON)
node <skill-dir>/scripts/panel.mjs which

# 1. Start the one-shot push (defaults to --no-browser; add --install only when authorized)
#    --url-file saves the two private header lines (mode 0600) and prints redacted JSON instead of the key
node <skill-dir>/scripts/panel.mjs push --lang zh-CN --url-file /tmp/rnl-panel.url /abs/path/top.sp
# Keep this process running in the background while opening line 1 of /tmp/rnl-panel.url in the panel.

# 2. Run commands on the open panel (pass --url-file, --url-env VAR, RNL_PANEL_URL, or --port P + RNL_PANEL_KEY)
node <skill-dir>/scripts/panel.mjs exec --url-file /tmp/rnl-panel.url list-comments --arg offset=0 --arg limit=20
node <skill-dir>/scripts/panel.mjs exec --url-file /tmp/rnl-panel.url focus --arg name=#M1 --arg factor=2
node <skill-dir>/scripts/panel.mjs exec --url-file /tmp/rnl-panel.url export-png --out /abs/path/view.png

# 3. Pull unsaved comments or sketches back to disk (omit --keep to clear Unsaved changes)
node <skill-dir>/scripts/panel.mjs pull --url-file /tmp/rnl-panel.url --out /abs/path/top.sp.comment.rnl

# 4. Re-push an updated netlist to the already-open panel (reuses port/key, redacts stdout by default)
node <skill-dir>/scripts/panel.mjs push --from-url-file /tmp/rnl-panel.url /abs/path/top.sp
```

Use `--url-file` on a **fresh** `push` to save the new session's header lines (mode `0600`), and `--from-url-file` when **re-pushing** to an existing panel tab (without overwriting the file). Whenever `push` targets an existing session (`--from-url-file`, `--port`, `--url`, or `--url-env`), `panel.mjs` redacts `#k=` and `key=` on stdout by default (`{"ok":true,"ready":true,"port":P,"reused":true}`); pass `--redact` to also redact a brand-new `push` without `--url-file`. Delete the temporary URL file once the session ends (or recover the URL from the panel status and pass it via `RNL_PANEL_URL` / `--url-env`). Omit `--session-file`, `--url-file` and `--redact` on a fresh `push` to stream the two private header lines directly to stdout, and never echo `#k=KEY` or `RNL_PANEL_KEY` into chat or logs. Set `RNL_VIEWER` to force a specific binary, or run `node <skill-dir>/scripts/panel.mjs --help` for every flag.

**Direct CLI (when Node 18+ is unavailable):** use `--panel-push`, `--panel-pull`, and `--panel-exec` with `rnl-viewer --serve` (desktop/portable, Viewer 0.6.6 or later) or `rnl-viewer-local` (standalone Linux):

1. Each CLI call starts a short-lived IPv4 loopback server only for that single
   exchange, waits for the open browser panel to claim `/panel/job` (further GETs
   return `204`) and post `/panel/result`, and exits on completion or timeout
   (60 seconds for push, 15 seconds for pull and exec; override with `--timeout SEC`).
   Pass `--panel-*` as the **first argument** after the program or `--serve` (desktop installs use `rnl-viewer --serve`; standalone Linux uses `rnl-viewer-local`):
   - `rnl-viewer --serve --panel-push [--port P] [--key K] [--level NAME] [--lang TAG] [--no-browser] [--site DIR] [--include-std] [--auto-include] [--timeout SEC] FILE`
   - `rnl-viewer --serve --panel-pull --port P [--key K] [--out FILE] [--force] [--keep] [--timeout SEC]`
   - `rnl-viewer --serve --panel-exec --port P [--key K] [--out FILE] [--timeout SEC] COMMAND [--arg KEY=VALUE]... [--json KEY=JSON]...`
   - Replace `rnl-viewer --serve` with `rnl-viewer-local` for the standalone local program.
   - Pass the session key via `RNL_PANEL_KEY` instead of `--key` when avoiding command-line exposure, and pass `--port P --no-browser` when pushing an update to an already-open tab.
   - `--panel-push FILE` bundles the entry's includes, matching companion comment files in the entry's folder (`<entry>.comment.rnl` and confirmed `<entry>.*.comment.rnl`), and local package files in that folder automatically; pass the entry netlist itself (or pass a `.comment.rnl` directly to open it as the entry).
   - **Keep `--panel-push` running while opening the URL.** It prints two private lines (`<url>` and `panel: port=P key=K`) and then blocks waiting for the page to claim the job; do not launch it detached in a short-lived shell that kills children when it exits. With `--no-browser`, run it asynchronously/in the background while opening the printed URL in the browser panel tool, and let it exit on its own once the exchange finishes.
   - For `--panel-exec`, `--arg KEY=VALUE` passes strings (except `true` and `false`). **Use `--json KEY=JSON` for numbers, arrays, objects and `null`** (for example `zoom`, `factor`, `padding`, `center`, `bounds`, `offset` and `limit`).

   Minimal three-step example (using the installed desktop binary; on PowerShell set `$env:RNL_PANEL_KEY = $key` and clear it afterward):

   ```sh
   # 1. Start the one-shot push (keep it alive while opening the printed URL in the panel)
   rnl-viewer --serve --panel-push --no-browser --lang zh-CN /abs/path/top.sp

   # 2. Run commands on the open panel (recover PORT and KEY from the panel URL, keep KEY private)
   RNL_PANEL_KEY="$KEY" rnl-viewer --serve --panel-exec --port "$PORT" list-comments --json offset=0 --json limit=20
   RNL_PANEL_KEY="$KEY" rnl-viewer --serve --panel-exec --port "$PORT" focus --arg name=#M1 --json factor=2
   RNL_PANEL_KEY="$KEY" rnl-viewer --serve --panel-exec --port "$PORT" set-view --json center='[10,15]' --json zoom=5
   RNL_PANEL_KEY="$KEY" rnl-viewer --serve --panel-exec --port "$PORT" export-png --out /abs/path/view.png

   # 3. Pull unsaved comments or sketches back to disk (omit --keep to clear Unsaved changes)
   RNL_PANEL_KEY="$KEY" rnl-viewer --serve --panel-pull --port "$PORT" --out /abs/path/top.sp.comment.rnl
   ```

   **Windows capture tip (GUI-subsystem `.exe`):** because `rnl-viewer.exe` is built with the Windows GUI subsystem, in **Git Bash / MSYS2** redirect stdout and stderr to a private temp file (rather than relying on a console pipe) while launching in the background, wait until line 1 (`http://127.0.0.1:...`) appears, pass that URL to your browser panel tool, and delete the temp file once `--panel-push` exits (never print the raw key or `#k=KEY` to chat):

   ```sh
   rm -f /tmp/rnl-push.out /tmp/rnl-push.err
   ("$EXE" --serve --panel-push --no-browser --lang zh-CN "$WIN_FILE" > /tmp/rnl-push.out 2> /tmp/rnl-push.err & echo $! > /tmp/rnl-push.pid)
   # Wait ~1-3s for line 1 of /tmp/rnl-push.out, open that URL in the browser panel,
   # then wait for PID to exit and delete /tmp/rnl-push.out (contains #k=KEY).
   ```

   In **PowerShell**, pipe `rnl-viewer --serve ... | Out-String` (or redirect with `Start-Process -Wait -RedirectStandardOutput`) for synchronous calls like `--panel-exec` / `--panel-pull` / `--version` so PowerShell waits for and captures the GUI-subsystem stdout. For `--panel-push`, run `& $exe --serve --panel-push --no-browser $file` in an async backgrounded shell (or `Start-Process -RedirectStandardOutput` while the parent shell stays alive), then store the key in `$env:RNL_PANEL_KEY` for `--panel-exec` / `--panel-pull` and remove the env var in a `finally` block.
2. Open the printed panel URL (`http://127.0.0.1:PORT/?shell=panel#k=KEY` or
   `localhost`) in a trusted browser panel using the same loopback host spelling
   and port as its requests (including when forwarding a port), and **keep the
   `#k=KEY` fragment in the URL** so the agent can recover the port and session
   key from panel status across restarts. Treat both printed lines as private —
   never echo the raw key or `#k=KEY` into chat or logs (the fragment can also
   appear in browser history and screenshots). If `HTTP_PROXY` or `HTTPS_PROXY`
   is set without `NO_PROXY=127.0.0.1,localhost`, clear or bypass the proxy for
   loopback panel and control URLs. The server
   enforces strict same-origin checks (`Origin` must match `http://<Host>`,
   `Sec-Fetch-Site` must be `same-origin`, and each header may occur only once).
   Both sides authenticate every request and response with lowercase hex
   HMAC-SHA256 using a fresh per-request nonce (`X-RNL-Panel-Nonce`); the raw
   `KEY` is never sent on the wire.
3. The panel stays usable while no backend is running: a panel-scoped Service
   Worker (`rnl-panel-v3`, network-first for panel/worker static assets while
   leaving non-panel tabs and `/panel/*` untouched) caches its static viewer
   assets, and IndexedDB stores the pushed circuit, current subcircuit level,
   and unsynced comments/sketches keyed by origin and session key. Reloading the
   panel (`F5`) offline restores them. Press `B` for the sketch pen, `X` for the
   sketch eraser (`C` is not bound to commenting), or click an existing sketch
   to select it and keep drawing on it; the comment-mark flyout also includes a
   confirmation-gated **Delete all comments** button for the current level.
   Pressing **Delete** on an open comment card (including when its reply box is
   empty, after `Escape` returns focus to the canvas, or with an unedited sketch
   selected) opens the same delete confirmation dialog (ignored during inline
   edits, active sketch drafts, or open menus). The
   sync status indicator shows `Unsaved changes (N)` (`pendingCount`), a monotonic
   count of unsaved write operations in this panel (not unread comments): every user
   or `--panel-exec` edit (including `comment-selection`) increments it, read-only
   commands such as `list-comments`, `focus` or `set-view` do not clear it, and it
   clears only after a verified `--panel-pull` with `ack: true` and no `--keep`. It
   polls automatically (and probes on focus/visibility or opening the popover), and
   lets the user download or copy the `.comment.rnl` text at any time. While edits
   are pending, a new `--panel-push` for the **same entry** preserves locally pending
   files that have not changed concurrently on disk, whereas pushing a **different
   entry** or a concurrently modified pending file is rejected with
   `pending-comments` (pull first). A push while a dialog or sketch draft is open is
   rejected with `busy`. Append
   `&lang=<TAG>` (for example `zh-CN`, `zh`, `en`) to the panel URL or pass
   `--lang TAG` to `--panel-push` to choose the UI language explicitly (ahead of
   the saved preference, host `systemLang`, and browser language); the active
   non-English locale catalog is cached for offline reloads. `--lang TAG` is persisted
   for the panel, whereas the host's `systemLang` is applied only when neither `?lang=`
   nor a saved preference exists and is **not** persisted (an offline reload without
   `?lang=` or a saved preference falls back to the browser language).
4. The browser panel has **no disk-write permission** and no server-side session
   file. Run `--panel-pull` to retrieve unsynced comment files as JSON, or pass
   `--out FILE` to write at most one changed file (a page-supplied path never
   selects the disk destination). Without `--force`, `--out` verifies the
   original SHA-256 against an existing file (or requires a new path for a new
   comment file), returning a conflict and keeping edits pending if the file
   changed on disk. The panel clears pending state only after a verified `ack: true`
   without `--keep`; when `--out` succeeds with `--keep`, the panel still updates
   its `baseHashes` baseline so a later pull to the same file succeeds without a
   spurious conflict. Run `--panel-exec` to invoke allowed viewer commands such
   as `export-png` or `export-svg` (returning image bytes to the CLI with `--out FILE`
   instead of triggering a browser download).

### Format 3 in a panel

Manifest pushes and the library commands require Viewer 0.7.0 or later.
Set `SKILL_DIR` to the installed skill directory and `PANEL_URL_FILE` to a fresh
private path as in the [panel workflow](#ephemeral-panel-mode-shellpanel-default).
Start the push in the background, open the URL while the helper is waiting,
then run `library-state` after the push completes.

```sh
node "$SKILL_DIR/scripts/panel.mjs" push --manifest analog.rnl.json --entry tb/top.sp --url-file "$PANEL_URL_FILE" &
# Open the private URL in the panel, then wait for the push to finish.
wait "$!"
node "$SKILL_DIR/scripts/panel.mjs" exec --url-file "$PANEL_URL_FILE" library-state
```

`--entry` selects a logical path in a local manifest. With an explicit entry or
more than 128 files, the panel can receive a partial snapshot. Pull pending
comments before switching entries, then push again with `--from-url-file`,
`--manifest` and the new `--entry`. The panel cannot browse the host filesystem.

[Discover the available commands](#operating-the-viewer-for-the-user) first.
Use the returned `mountId` and `logicalPath` values for changes.

| Command | Use |
| --- | --- |
| `library-state` | Inspect the session, mounted libraries, active entries, files and overrides. Pass `mountId` to inspect one scope. |
| `library-load` | Supply exactly one of `manifest`, an authorized local `path` or an HTTPS `url`. The panel accepts only an inline Format 3 `manifest` with `text` for every file. Optional `entry` selects a file. `applyConfig` defaults to false. |
| `set-redirect` | Pass `mountId`, referring `logicalPath`, `kind` (`include`, `package` or `subckt`), `match` and target `to` in that scope. To clear this override, pass `clear=true` in place of `to`. |
| `library-remove` | Pass `mountId` and `logicalPath` to exclude one file. Omitting `logicalPath` removes the entire mount or clears the session. Confirm that scope before acting. |

### Alternative: long-lived serve mode (`?shell=local`)

Use this only when the host is confirmed to keep background processes alive
across turns, the file is **not** inside a dot-prefixed hidden folder (such as
`.claude/` or a hidden session/scratch folder, which `--serve` rejects with HTTP 403 — copy it to
a normal folder or use `--panel-push` instead), and you want automatic reload on
every disk change. Requires RNL Viewer 0.6.5 or later.

1. **Start it once in the background** on the absolute path of the entry file,
   using the binary prefix from the table above (for example
   `rnl-viewer --serve --no-browser --reload-on-change "C:\work\top.sp"`, or
   `rnl-viewer-local --no-browser --reload-on-change /absolute/path/top.sp`).
   With `--no-browser` it opens no window and prints the one-time start address
   `http://127.0.0.1:PORT/__start?t=TOKEN` on the **first line** alone (followed
   by the page's own address and process id). `--reload-on-change` (from 0.6.5
   on) turns on **File › Reload Changed Files Automatically** for that run
   without saving it, redrawing when a file changes on disk while keeping level,
   zoom and selection (unless a preview is open or the page has unsaved edits).
2. **Open that address in the browser panel.** It redirects to
   `http://127.0.0.1:PORT/?shell=local` and keeps the session key in that tab.
   Never open the `__start` address a second time.
3. **After changing the netlist**, let `--reload-on-change` refresh it or press
   `F5`. Keep the same server running rather than starting another per look.
4. **Stop it when the work is done** by its process id (or `Ctrl-C`), so
   background processes do not pile up.

The page shows the comments of the netlist too, and an agent can write one from it
([comments.md](comments.md#in-the-viewers)).

A panel that shows pages in an `iframe`, such as VS Code's Simple Browser, shows
nothing: the page may not be framed. The page fits a panel 380 pixels wide and
more; a narrow one shows the drawing and the side panel as two pages, switched at
the bottom.

## The VS Code viewer

Viewer 0.7.1 includes `RNL-Viewer-0.7.1-vscode.vsix` for VS Code 1.90 or newer and compatible editors. The universal extension bundles the four pinned public packages for offline use. Download the `.vsix` and verify it against `SHA256SUMS.txt`, then run **Extensions: Install from VSIX…** in VS Code or use the command below. [GitHub releases](https://github.com/rich-netlist/rnl/releases)

```sh
code --install-extension "RNL-Viewer-0.7.1-vscode.vsix"
```

Format 2 library manifests (`rnl.lib.json`, `<name>.rnl.lib.json`, or `rnl-library.json`) open via **Open in Viewer** without altering the default JSON editor. In a trusted workspace, run **RNL: Start Agent Control**, open a Viewer tab and start a new integrated terminal. The terminal receives `RNL_VIEWER_CONTROL_URL` and `RNL_VIEWER_CONTROL`. Keep the token private. **RNL: Stop Agent Control** ends the session.

If the RNL Viewer extension is installed, an agent or application can open a netlist beside the current editor with the editor's URI handler. Use `vscode://rich-netlist.rnl-viewer/open?file=...` in VS Code, or the corresponding URI scheme of the editor that hosts the extension. Percent-encode the entire absolute path as the `file` value. For example, `/work/circuit/top.sp` becomes `vscode://rich-netlist.rnl-viewer/open?file=%2Fwork%2Fcircuit%2Ftop.sp`.

Use a path on the machine where the workspace extension runs. The file must exist inside the current workspace or be readable under an open viewer's existing grants. The URI only opens the viewer. Later changes saved to the netlist appear in the same tab when automatic reload is enabled.

## Checking for skill updates

The published RNL skill follows `main` on the project site (see the [For agents](https://rich-netlist.github.io/rnl/en/agents.html) page and [`llms.txt`](https://rich-netlist.github.io/rnl/llms.txt)). `SKILL.md` records the covered release versions, not a git commit hash, so compare the installed files against the published manifest:

- Manifest (commit, zip URL, and per-file byte count and SHA-256): <https://rich-netlist.github.io/rnl/skill/manifest.json>
- Checksums (zip and every file): <https://rich-netlist.github.io/rnl/skill/SHA256SUMS.txt>
- Archive (unpacks the `rnl/` folder): <https://rich-netlist.github.io/rnl/skill/rnl-skill.zip>

**Line-ending note (Windows):** `manifest.json`, `SHA256SUMS.txt` and `rnl-skill.zip` are built with Unix **LF** line endings. If a local skill folder was copied from a Windows git checkout with CRLF (`core.autocrlf=true`), raw hashes will differ even when the text is identical. Normalize `\r\n` to `\n` when comparing, or install/update by extracting `rnl-skill.zip` instead of copying a CRLF working tree.

Compare the installed `<skill-dir>` against `manifest.json` with Node 18+ (Bash/zsh; in Windows PowerShell 5.1, avoid passing double quotes inside `-e '...'` and pipe the script body via `@' ... '@ | node - "<skill-dir>"`):

```sh
node -e '
const fs = require("node:fs"), path = require("node:path"), crypto = require("node:crypto");
const dir = process.argv.at(-1);
fetch("https://rich-netlist.github.io/rnl/skill/manifest.json")
  .then(r => { if (!r.ok) throw new Error("HTTP " + r.status); return r.json(); })
  .then(m => {
    const diff = m.files.filter(f => {
      const p = path.join(dir, f.path);
      if (!fs.existsSync(p)) return true;
      const raw = fs.readFileSync(p, "utf8").replace(/\r\n/g, "\n");
      return crypto.createHash("sha256").update(raw, "utf8").digest("hex") !== f.sha256;
    }).map(f => f.path);
    console.log(JSON.stringify({ commit: m.commit, upToDate: diff.length === 0, changed: diff }, null, 2));
  });
' "<skill-dir>"
```

**Updating:** ask the user before overwriting an installed skill directory unless already authorized. Download `rnl-skill.zip` and `SHA256SUMS.txt`, verify the zip's SHA-256 (matching the `  rnl-skill.zip` entry), and extract into the parent skills directory (for example `~/.claude/skills/` or `~/.codex/skills/`)—ideally replacing the `rnl/` folder from a clean temp extraction so removed files do not linger. If the user keeps separate copies for multiple agent tools, update each one. To also check whether `rnl` CLI or RNL Viewer has a newer release, see [Download a ready-to-run CLI](#download-a-ready-to-run-cli) (`core-v*`) and [Installing and launching the desktop viewer](#installing-and-launching-the-desktop-viewer) (`viewer-v*`).

## Licences

The `rnl` command, the npm package's JavaScript and the viewers are under the MIT licence. The standard packages and the examples are under CC0-1.0, the text of the standard and of the guide under CC-BY-4.0. The npm package holds the metrics of the font Noto Sans SC, copyright 2014-2021 Adobe, and the viewers embed the fonts they draw texts in, Noto Sans SC Regular and Bold: both under the SIL Open Font License 1.1. This package's own terms are in `LICENSE.md`.
