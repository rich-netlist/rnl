# web

The web viewer: the page of the RNL viewers ([`apps/viewer-ui`](../viewer-ui/README.md)) in a browser, with the shared core built as WebAssembly and run in a module Worker ([`bindings/runtime-wasm`](../../bindings/runtime-wasm/README.md)), as [decision 0008](../../docs/decisions/0008-shared-core-per-platform-frontends.md) decides. It is a static site with no server code: files opened from the computer are read in the page and sent nowhere. Like the desktop viewer ([`apps/desktop`](../desktop/README.md)) it can edit the text and apply the changes; Download File downloads the file shown ([decision 0011](../../docs/decisions/0011-viewers-edit-the-text-and-write-only-what-the-user-saves.md)) without writing back to its source. It shows the same panels: the drawing, the netlist text, the problems and the hierarchy, with the selection followed between the drawing and the text.

- **File › Open File** (Ctrl+O) opens one or several files. With several, the one that is not mostly included (`.inc`, `.lib`, `.rnl`) is opened, whatever its name; when more than one could be the netlist, the page asks which. The files a netlist includes are found among the files chosen with it, by their relative paths.
- **File › Include Folder (with Sub-folders)** adds the netlists and packages of the folder and of all its sub-folders to the Library file pool, with their directory structure. Click a file in the pool to open it.
- **File › Open URL** opens a netlist on a web server, and fetches the files it includes relative to the address it was served from, after any redirect, `../` included. `?url=ADDRESS` in the page's address opens one at start, resolved against the page, such as `?url=samples/cases/04-hierarchy.sp`. An include that cannot be fetched (not found, no answer, nothing sent for 30 seconds, or not allowed by the server's CORS headers) is missing like any other; a netlist that cannot be fetched is an error that names its address.
- Dropped files open as with Open File; dropped folders are added as with Include Folder.
- **File › Load from Clipboard** (Ctrl+Shift+V) opens the clipboard's text once the browser lets the page read the clipboard, which it may ask you first: the page shows the text, with what it will be read as, a SPICE or Spectre netlist or a package, and opens it on **Load**, with file pool entries available to bare includes.
- **File › Reload** (F5) reads the document again, not the page, keeping the level, the view and the selection. A URL is fetched again past the browser's cache. Files are read again from what the browser holds of them: a dropped file as it is now, but a file chosen with Open File or Include Folder only as it was when it was chosen; once it has changed, Reload says to open it again.
- **Edit › Edit Text** (Ctrl+Q) switches the netlist text to edit, a text box for each file; **Edit › Apply and Exit Editing** (Ctrl+Enter) builds the document again from the texts held, in the core, over the files as they were read, and draws it; **Edit › Discard Changes** (Ctrl+Shift+Backspace, button **Discard and Exit Editing**) drops unapplied editor changes after confirmation while keeping previously applied unsaved changes; **File › Download File** (Ctrl+S) downloads the file shown, with the line ends it had, as UTF-8; nothing is written where a file was read from. Changes not applied are shown as such, a dot marks the tab of each file with changes not saved, and File › Reload, opening another file and closing the page ask first ([the page](../viewer-ui/README.md#editing-the-text)). Plain-clicking a resolved `.include` link navigates the Netlist pane in context with a clickable return path bar without leaving the schematic or solved preview; Shift-click opens the included file independently in a new viewer.
- **File › Use Standard Package** (and the Netlist checkbox) is on by default, independently of **Auto Include**, applying `rnl-std-all` when reading and solving unless the netlist header or a top-level include sets or disables it explicitly (the CLI still requires `--include-std`). Viewing and toggling never modify files; downloading the entry or a solved copy that writes the entry records `@USE-PACKAGE(name="rnl-std-all", version="0.4")` when supplied implicitly, while saving a child file alone leaves the entry untouched ([Use Standard Package](../viewer-ui/README.md#use-standard-package)).
- **Comments and comment files** (spec 2.10): the Comments panel (key `8`), **Edit › Comment on Selection** and mark tools (`B` sketch pen, `X` sketch eraser, `R` rectangle, `A` arrow, `P` point) write new comments into a separate companion comment file (such as `<source>.comment.rnl`) by default while keeping the active subcircuit level; **View › Show Comment Marks** toggles marks (never exported), multiple floating cards stay open independently per drawing, `Ctrl+S` / `Cmd+S` still triggers **Download File** while a comment card has focus, and read-only/sealed files offer **Download Copy** ([Comments and comment files](../viewer-ui/README.md#comments-and-comment-files)).
- **View › Minimal Mode** (`M`, or `?minimal=1` in the full Viewer URL) fills the page with the drawing and floating controls; **Full Viewer** restores the panels.
- **File › Download Project** opens a review dialog listing the files that will go into the ZIP archive (`rnl-project.json` plus the Library's eligible files), with all eligible files selected by default, highlighting **Extra files** and **Clipboard content** for optional per-export exclusion while locking the entry and required dependencies, and checks the selected archive in memory for reopen conflicts before writing. **File › Open Project** reads one back, from the web or the desktop viewer ([Projects and manifests](#projects-and-manifests)).
- **File › Download Manifest** downloads the manifest of the Library's files by their addresses alone, when every one has one and is as it was fetched; **File › Load Manifest** opens such a manifest file as `?manifest=` would.
- **File › Export Image › Export SVG / Export PNG** saves the whole of the level shown, not the part in view, as the core draws it with its overlays (`rnl_view::overlays::svg`, as `rnl render --usages --currents` does): usages and current directions as the drawing shows them, on or off, each usage in its colour and hidden ones left out; no selection, hover or grid; an opaque paper, light or dark as the page's. The page's fonts that its texts use go into the SVG, so it shows the texts as the page does elsewhere too. The PNG is that SVG drawn by the browser at twice its size (at most 16384 pixels a side). It is named after the file and the level. The web downloads it.
- **View › Show Current Directions** draws an arrow at each terminal with `@CURRENT("in")` or `@CURRENT("out")`, off to begin with and kept in the browser; the Usage tab frames usages. Both are inspection overlays whose geometry comes from the core, the same as `rnl render --currents --usages` ([decision 0014](../../docs/decisions/0014-inspection-overlay-geometry.md)).
- **Help › About** names the version and the commit the site was built from. The browser tab is named after the document.
- The bar above the drawing shows the hierarchy path to the level shown, a segment per subcircuit instance gone down into, each going back to its level, as in the [desktop viewer](../desktop/README.md).
- Resting the pointer on an instance or a net shows its name beside it (**View › Show Names on Hover**, on to begin with and kept in the browser). **View › Show Roles on Hover** (off to begin with) adds the role of the object in its first usage, and the Usage panel lists the usages of the selected instance, net or terminal, as in the [desktop viewer](../desktop/README.md). A click on a label selects the instance or net it is attached to, the selected object's labels are marked, and a click on several objects at once opens a list of them beside the pointer to choose from, as in the [desktop viewer](../desktop/README.md).
- **View › Grid** shows a light grey grid under the drawing, dots or lines at every unit of the scene, coarser when zoomed out, and the axes through the origin, as in the [desktop viewer](../desktop/README.md); G shows and hides it, and the settings are kept in the browser for the next visit. The status bar shows where the pointer is on the drawing, in units with y up.
- **Help › Desktop Viewer** opens the project site's page of the tools in a new tab, where the desktop viewer is downloaded: in the first of the browser's languages that the project's list of languages offers ([`i18n/languages.json`](../../i18n/languages.json), by its `matches`), else [in English](https://rich-netlist.github.io/rnl/en/tools.html), the site's default.
- Packages found by name (16.2) come from the file pool before bundled packages; a package file named by path is tried relative to the file that references it.

Text is decoded as `rnl` decodes it, UTF-8 or else Latin-1, so a document is the one `rnl view` and the desktop viewer give for the same files, but for the paths that name them. Files opened from the computer are named in the workspace as `/NAME`, and a folder's as `/FOLDER/SUB/NAME`; a URL's files by their paths on the server that served the netlist, after any redirect, such as `/netlists/a/top.sp`, or `/top.sp` at its root, so that a URL that redirects opens as the one it redirects to. A netlist served at a directory's address is named after the directory, or after the server at its root, such as `/example.org`. The workspace has nothing above its root: an include such as `../x.inc` of a file opened from the computer is missing, not a file of that name opened with it.

## External manifests

`?manifest=ADDRESS` opens the files an external manifest lists, at a commit of a public GitHub repository, such as the manifests the [RNL gallery](https://rich-netlist.github.io/rnl/en/gallery.html) writes; `?url=` is unchanged, and the page takes one or the other. The reading is `core/manifest.js` (`bindings/runtime-wasm/js/manifest.js`, also `@rich-netlist/runtime/manifest`), which tools in Node can use too:

- The manifest is format 1; a newer format asks for a newer viewer. Its `base` and each file's `url` are https addresses (http only on this computer, as a page in development has), such as `https://raw.githubusercontent.com/` at one commit for the RNL gallery's; every file has its SHA-256 and size; its paths relative without `..`, and its files at most 300, 2 MB each and 20 MB in all.
- Every file is fetched from `base`, six at a time, with the count shown while it loads, and its bytes checked against its SHA-256 before they are decoded; a file that does not match, is missing or cannot be fetched stops the opening, and the error names it. A file with a `url` of its own, such as a public package under `.packages/`, comes from that address instead, checked the same way, without asking.
- The formats a manifest gives, `formats`, are chosen for those files as if the user had chosen them in the Library, once: a later choice, or Reload, keeps the user's.
- The files go under `/<id>/` in the workspace, read only (their text can be edited and the changes applied, and Download File downloads it; nothing is saved over them), and the Library lists them in a group of their own, *From external manifest · id · read only*, with their directories. They are searched as the Library's files are, for bare includes, packages by name and Auto Include, by any file opened, theirs or not. The manifest's `pool` is the build's pool, in its order: a bare include falls back to it by file name, and a package by name is found in it first; relative includes resolve as usual.
- The document opens on the manifest's `level`, a subcircuit's name or "(top)" for the netlist's own level, or on `?level=` when the address gives one; a subcircuit the netlist has not is told, and the default level is shown. The level is shown in the entry's document, with all it includes, also when an included file defines the subcircuit; the embed's `level` and `?level=` do the same.
- A slim bar above the drawing shows what the manifest gives of its title (in the page's language), its author and its source, `repo@commit` linked to the manifest's `source.url`; a manifest that gives none of them has no bar.
- Reload (F5) fetches the manifest and the files again.

A manifest of links, which Download Manifest writes and Load Manifest reads, has no title or source: it opens without the bar.

In an embedded canvas, `?embed=1&manifest=` and the `open` message's `manifest` field (instead of `url`) do the same, without the bar and the Library.

## Projects and manifests

A project, a gallery design and a manifest of links have one manifest format, format 1, which `manifest.js` reads and writes (a copy of `bindings/runtime-wasm/js/manifest.js`, `@rich-netlist/runtime/manifest`, which a test keeps the same). Each file is listed by its relative path with the SHA-256 and size of its bytes, and is taken from its `url`, or from the archive the manifest is in, or from `base` joined with its path. In an archive, a file's `member` is its name there when the archive's portable name is not its path: a project's `gain%20.inc`, which its netlist includes by that path, is `gain%2520.inc` in the archive; `pool` is the build's pool in its order, `formats` the parse format chosen for some files, `level` a subcircuit's name or "(top)", `file` the file that level is written in when it is not the entry (a file the entry includes, which opens in the context of the entry; a manifest without it means the entry, and a viewer that does not know it opens the level by its name alone), `settings` the Library's (`autoInclude`), and a desktop project's `paths` record its PATH directories, whose files it copied under `PATH/<n>-<name>/` and put in `pool`.

- **Download Project** (web) and **Save Project** (desktop) first capture drafts and resolve dependencies from the original library context (including pool, relative and `searchPaths` files read by reachable visited format 2 bound units), then open a review dialog with all eligible files selected by default, highlighting **Extra files** and **Clipboard content** for optional per-export exclusion without altering the Library or drafts. The entry, active view and required dependencies stay locked; optional comment files can be excluded alone, while excluding an optional netlist removes its dependent comment files. Unedited files keep their original bytes (UTF-8 BOM, CRLF, Latin-1), formats are frozen per source, and whole-archive sidecar ownership keeps comment files tied to their own netlist. Before writing the ZIP, the Viewer verifies the final selected bytes in memory using reopen semantics and blocks shadowing/redirection or ambiguous subcircuit resolution (case-insensitive in SPICE, case-sensitive in Spectre), keeping the dialog open to adjust or cancel. The desktop's files lose the directory all of them are in, so that includes between them resolve where the project is opened. Portable format 1 archives do not encode every format 2 binding: unvisited bound units and aliased bindings may still require opening the original format 2 library folder ([Review a project ZIP](../viewer-ui/README.md#review-a-project-zip)).
- **Open Project** reads the archive, checks every file against the manifest, and makes the project's pool the Library's files, with the formats and settings it gives; its entry opens at its level. The web keeps the files under `/<name>/` in the page; the desktop asks for a folder to write them in, starting where the archive is, and asks before replacing files there; its Save Project then offers to save to the archive it opened. Opening a project does not change the desktop's PATH.
- **Display settings.** A manifest may propose display settings, `display`: the view of its `level` (`{ "fit": true }`, or `{ "center": [x, y], "scale": k }` in the drawing's units and pixels per unit), the `background` (`light` or `dark`), `colors` of the colour scheme by their names, whether `names`, `roles`, `usages`, `currents`, `origins`, `flylines`, `net-labels`, `layout`, `skeleton-parts` and `skeleton-wires` are shown, and the `grid` (`none`, `dots` or `lines`). `?manifest=`, Load Manifest and Open Project list those it has, each with a box ticked, and apply the ones kept: they hold while a file of the manifest (or of the project) is shown, go back to your own settings for another file and come back, unasked, with a file of it again; they are never written into your settings, and a setting you change meanwhile is yours. The view is set when the manifest is opened. A setting this viewer does not know is told and kept. Download Project, Save Project and Download Manifest ask whether to write the display settings shown into it. Embedded viewers do not apply them: an embedded drawing sets its display through its URL parameters or messages ([Embedding](#embedding)).
- A project's archive holds at most 5000 files and 1 GiB, and a file may be larger than a fetched manifest allows. The web opens projects of at most 256 MB, as its WebAssembly core holds a project's texts several times over; a larger one is to be opened in the desktop viewer.

### Libraries read in place (format 2)

Name the manifest `rnl.lib.json` or `<name>.rnl.lib.json`. Existing `rnl-library.json` files and other JSON names still work. Use **File › Open File** or drop the manifest, then choose its folder when prompted. A browser needs this second choice to read the unit files. **File › Open Library Folder** opens the folder directly.

*The web, desktop and local viewers open a library. `manifest.js` checks a manifest (`checkLibrary`), and `units.js` opens its units.*

Format 2 describes a library of units, such as one an external tool keeps, so that the viewers open it where it is: no file is copied or rewritten, and nothing is written beside it. The tool that keeps the library writes the manifest; the viewers know only the manifest, never the library's own format. Everything format 1 has stays, with the same meaning (`title`, `author`, `source`, `files`, `base`, `pool`, `formats`, `level`, `settings`, `display`); format 2 adds the units and what they share.

- **Units.** `units` maps an opaque id to a unit. The id is any string of 1 to 256 characters and means nothing else: it is not a path and not a hash, and two ids are equal only as strings. A unit has:
  - `dir`, its folder, and `entry`, its netlist in that folder; the files the entry includes are read as they are, relative to it;
  - `definitions`, the names of the subcircuits it defines, which other units may use; a unit with none is only an entry, such as a test bench;
  - `symbol`, optionally, the RNL package file its instances are drawn with, and `label`, optionally, the name the viewers show for it;
  - `uses`, which binds the names its netlist instantiates to other units: `{ "name": "id" }` for the unit's only definition, or `{ "name": { "unit": "id", "definition": "name" } }` when it has several. A name need not be the definition's own name.
- **Entries.** `entries` lists the ids of the units offered to open, in order; the first opens when the manifest is opened, at `level` when it gives one. A unit that is not an entry is reached by descending into it.
- **Each unit is read alone.** A unit is built as its own document: its entry and what it includes, with the library's packages and search paths. A bound instance has the ports of the definition it is bound to, which must be in that unit's `entry` itself, not in a file it includes, and is drawn with the unit's symbol: of the unit's `symbol` file, the symbol named like the definition (`$strongarm_comp`), else the file's only symbol, else the default box, with a warning. Descending into it opens that unit, as crossing into another file does. So two units may define the same name, and a library may hold several versions of one subcircuit: what a name means is decided per unit, by its `uses`, never in one namespace for the whole library. The symbol files of the units a unit uses are read in its build as inline copies, so two symbol packages of the same name and version do not meet. Diagnostics name the unit's own files and lines. Where more than one unit defines the name of a level shown, the breadcrumb adds the unit's `label`, else its id.
- **Names are matched as the netlist's language matches them**: a name in `uses` matches an instance's subcircuit name as the parent's host language compares names, without case in SPICE and CDL, and in Spectre exactly, after its escapes (`a\-b` is `a-b`). A key is written as the name means, with no escapes.
- **Leaves.** A name not in `uses` is found as in any build: in the unit's own files, then in the library's search paths and packages. `leaves`, for the library, lists the names that are meant to stay outside it, such as cells of another library that is not given; their instances are drawn with the symbol found by name, or as an instance without a definition, and are not reported as missing files. Devices, models and modules found by name need no entry.
- **What the units share.** `packageDirs` lists the folders of the packages every unit is built with, and `searchPaths` the folders searched for bare includes, each in its order of precedence: the first that has a package or a file wins. `pool` keeps its meaning.
- **Paths.** Every path is relative: `dir`, `symbol`, `packageDirs` and `searchPaths` to the manifest's folder, `entry` to its unit's `dir`. A manifest read from local files may name folders outside its own, such as a library that a workspace reaches, but never a hidden one (a name that starts with a dot), the root of the file system or the user's home folder; a path is checked as the file system resolves it, so a link counts where it leads. The local viewer allows the folders the manifest names, and its symbol files alone: not the manifest's own folder, and nothing above them. On the web, the folder the user chose holds everything: a unit outside it cannot be read there, and the error names the unit. A manifest fetched from an address keeps format 1's rules: its files are listed in `files`, with no `..`.
- **Hashes.** A file fetched from an address must have its SHA-256 and size, which are checked, as in format 1. Files read in place need neither, as they are read as they are now; a hash given is checked. Reload reads the manifest again, and the files of the unit shown and the symbols it uses.
- **Opening.** The web viewer opens a folder (File › Open Library Folder) whose manifest is one of the JSON files in the folder itself, known by its content (format 2, with `units`), not its name: with several, the user picks one, and with several entries, the unit to open. The desktop viewer opens a folder the same way, and also a manifest given on the command line or with File › Open, known the same way, whatever its name: any other file opens as itself. It reads a unit's files where they are, its bound units and their symbols too, with the library's `packageDirs` and `searchPaths` searched before PATH. The local viewer opens one as the desktop does, from the command line, File › Open and File › Open Library Folder, and allows exactly the folders its manifest names (apps/local/README.md).
- **Limits and errors.** At most 10 000 units, 100 000 names bound in all, and a manifest of 256 MiB; past one, the error names the limit. A `uses` that names a unit or a definition the manifest has not, or a short binding to a unit with several definitions, is an error that names the unit and the name; so is a cycle of `uses`, a unit that comes back to itself, which the error names in order. Same-named format 2 libraries stay isolated per workspace, and multiple units sharing an entry file resolve bindings per unit.

A small library: a test bench and two comparators that both define `strongarm_comp`.

```json
{
  "format": 2,
  "title": "Comparators",
  "entries": ["tb"],
  "packageDirs": ["shared/packages"],
  "searchPaths": ["shared/models"],
  "leaves": ["nch_lvt", "pch_lvt"],
  "units": {
    "tb": { "dir": "benches/tb", "entry": "tb.scs", "uses": { "dut_fast": "cmp-a", "dut_low_power": { "unit": "cmp-b", "definition": "strongarm_comp" } } },
    "cmp-a": { "dir": "units/cmp-a", "entry": "cmp.scs", "definitions": ["strongarm_comp"], "symbol": "interfaces/cmp/symbol.rnl", "label": "comparator, fast" },
    "cmp-b": { "dir": "units/cmp-b", "entry": "cmp.scs", "definitions": ["strongarm_comp", "latch"], "symbol": "interfaces/cmp/symbol.rnl", "label": "comparator, low power",
      "uses": { "dyn_latch": { "unit": "cmp-b-latch", "definition": "latch_v2" } } },
    "cmp-b-latch": { "dir": "units/latch", "entry": "latch.scs", "definitions": ["latch_v2"] }
  }
}
```

## Touch and small screens

- **On the drawing**, one finger drags the view, two zoom it around their middle as they spread or pinch, and drag it as their middle moves; a tap does what a click does (a finger may move about 10 pixels and still tap) and a double tap what a double click does, once: the page tells taps itself, as WebKit makes no double click of them. Gestures on the drawing neither scroll nor zoom the page; elsewhere the browser may zoom the page. A finger shows no hover names. The mouse, the wheel and the keys are as on a desktop, on a laptop with a touch screen too.
- **A phone** (`(max-width: 599px), (pointer: coarse) and (max-height: 499px)`: narrow, or a touch screen's low, upright or lying down; a narrow window too, and a low one of a mouse not) shows two pages, the schematic and the side panel, each the whole screen; the bar at the bottom switches them, and each stays as it was left: the view, the level, the selection, the panel's view and where its text is scrolled. With a selection, the status bar's View in Netlist shows its line in the netlist, and View in Drawing brings it into the middle of the drawing. Opening a file, going into or out of a subcircuit, and picking a level in the hierarchy show the schematic. A phone starts on the schematic. The netlist's options are behind its Options button; lying down, the switch bar is at the end of the status bar's row and the problems start folded to their heading.
- **Upright and narrow, and no phone** (`(max-width: 1023px) and (max-aspect-ratio: 4/5)`: a tablet held upright, a narrow window), the side panel is under the drawing, as wide as the screen; at first a little less than half the room the two share, and at most two fifths of the screen. Its handle drags it taller or lower, from its tabs to what leaves the drawing 80 pixels, and the height is kept (`panel-height`). The netlist's file and options are on one row there, the options scrolled sideways, and a short pane gives the netlist its lines before the problems theirs, down to a row of them. There, and on a phone, the problems are as tall as what they hold, at most their height. Hide the Side Panel folds it to its tabs; a tap on a tab unfolds it.
- **On a touch screen** (`pointer: coarse`) the menu titles, the tabs, the side panel's buttons, the up button and the Problems heading are at least 44 pixels, the menus' rows 40, the open badge of a subcircuit instance 32. The tabs show no keys and scroll sideways when they do not fit, and the status bar says a double tap opens a subcircuit instance. A menu taller or wider than the room it has moves left or scrolls, its submenus then under their entries. A tap on a menu item chooses it as the finger lifts.
- The status bar cuts a long name of the selection short, so the zoom stays on the screen. Embedded viewers keep their one-canvas layout.

## File pool and search paths

The first sidebar tab, **Library**, groups the session's searchable files. Opened format 2 libraries appear in the **Library manifests** group with their units and origins (kept isolated per workspace). Opening a file with Open File, a drop, the command line (desktop), or `?url=` (web) also adds it to **Files**, without duplicates. **Include File** adds selected netlists or `.rnl` packages; **Include Folder** recursively adds files with netlist/package extensions (`sp`, `spi`, `spice`, `cir`, `ckt`, `net`, `netlist`, `inc`, `lib`, `scs`, `rnl`), preserving their directories. Click a pooled file to open it. **Exclude** removes it from the search pool, without deleting the file or closing an already open document. Pool changes rebuild the current document while keeping edited text and the view; edits not yet applied remain unapplied.

Built-in standard packages, the series 0.4 that the core bundles, are in the initially collapsed **Built-in** group, with **read only** badges. They can be opened and edited, but never saved over, and cannot be excluded. The pool itself lasts for this viewer session. Files starts expanded; group collapse state lasts only for this session, and a newly added file expands Files. Matching root-file rows are highlighted across all groups; selecting an included Netlist tab does not change that highlight.

Clipboard text occupies one separate **temporary · not searched** row above the groups. It never enters include/package lookup. Click it to return to its last applied text; unapplied edits follow the usual file-switch confirmation. The next paste replaces this slot, and closing or reloading clears it.

Relative references are tried first. For a bare include filename only, a missing relative file falls back to the pool, then the desktop's PATH directories in their displayed order; a hint names the selected file. A path containing directory components does not use include fallback. Packages referenced by name search the pool, then PATH, then bundled packages. Version selection still follows 16.2: an exact version, or the specified compatible/newest version; copies of the same version follow search order. Thus a user's `rnl-std` can override the built-in copy (16.3).

Within each package directory, `<name>.rnl` is preferred, then `<version>/<name>.rnl`, then other `.rnl` files (including version directories). Every candidate's `PACKAGE` header is checked. A conventional filename with the wrong package name or no valid header produces a warning. A different filename is valid; filenames are a tool search preference, not a language requirement.

The browser cannot access arbitrary local directories. The note at the bottom of Library explains this limitation; use Include File/Folder instead. The pool is held in page memory, not IndexedDB, and is cleared when the page closes or reloads. Local files are not uploaded. Packages in the pool are passed to the WebAssembly core with the `pool` request field; relative URL includes are still fetched by `collect` before a fallback is final.

**File › Include Public Package…** reads the latest [rnl-packages catalog](https://rich-netlist.github.io/rnl-packages/catalog.json) at runtime and verifies each downloaded file with SHA-256 before adding it to the pool. It works in embedded viewers too. If the catalog is unavailable, Library shows an explanation while built-in packages remain available. Only the standard series is copied to `dist/libraries/`. `public-packages.json` configures the catalog URL; builds accept `RNL_PACKAGE_CATALOG`, or `RNL_PACKAGE_FIXTURE` for an offline fixture directory generated by `python scripts/packages.py fixture`. Tests use the locked fixture and block the online catalog. Legacy public library URL paths resolve through the catalog; transferred sessions retain package text and pool paths. If a package references another optional package, include that package too.

## Building

```bash
node apps/web/build.mjs
```

builds the core with [`bindings/runtime-wasm/build.mjs`](../../bindings/runtime-wasm/README.md#building) and puts the site into `apps/web/dist/`, which git ignores: the page from `apps/viewer-ui` without its README, its `package.json` and the desktop shell; the binding's modules and the WebAssembly module in `core/`; `locales/`, the languages of the interface, their catalogs and `keys.json`, the English texts that some catalog translates (the page reads the catalog of its language only) from [`i18n/`](../../i18n/README.md), which the page reads (`languages.json`, `<code>.json`); and `about.json`, with the independent Viewer `version` from the desktop manifests, the workspace `coreVersion` and the build `commit` for the About box. It needs Rust with the `wasm32-unknown-unknown` target and Node 18 or later, and no npm packages.

The page's `fonts/`, the drawing's web fonts ([decision 0009](../../docs/decisions/0009-fonts-shipped-with-the-core.md)), comes with it when it is there. Write it first, with Python 3, fontTools and brotli:

```bash
pip install fonttools brotli
python scripts/fonts.py web
```

Without it the build says so, and the drawing falls back on the fonts installed on the computer ([Fonts](../viewer-ui/README.md#fonts)).

| Option | |
| --- | --- |
| `--no-core` | Take the core as `bindings/runtime-wasm/build.mjs` last built it, without building it again. |
| `--no-solver` | Leave out the solver's module and its Worker ([Solving in the browser](#solving-in-the-browser)), which the build otherwise makes beside the core: 7 MB, 2 MB compressed, read only by a page that solves. The local program's build leaves it out, as its page solves with the program. |
| `--samples` | Copy the conformance corpus's [`cases`](../../tests/conformance/README.md) and `equivalence` files into `samples/`, for trying the viewer and for tests. |

| Environment | |
| --- | --- |
| `RNL_STORAGE_PREFIX` | Put this (1 to 32 letters, digits, `.`, `-` or `_`) before the name of every value the page keeps in the browser's storage, so that this build and another on the same origin, such as a frozen older Viewer beside the current one, keep their settings apart. None by default, and the default build is the same as before. It does not apply to the desktop viewer, which keeps its settings in its own file. |

The site is 26 files and 1.36 MB, the licence of the fonts' metrics in `fonts/OFL.txt` among them, of which the core is 1.22 MB, 412 KB gzip-compressed; the web fonts add 232 files and 17.6 MB, of which a browser downloads only the slices a drawing uses, and the samples 0.70 MB.

## Preload hints

A browser finds a page's scripts one level of imports at a time, and the core's WebAssembly only once the shell, the core's client and its Worker have loaded, so a first visit waits for a chain of round trips before the largest file even starts. `build.mjs` therefore writes hints into the built `index.html` ([`preload-hints.mjs`](preload-hints.mjs)): a `modulepreload` for every module the page imports statically (from its scripts, the web shell and the core's Worker), and a `preload` for the core and the small files read at start (`about.json`, `commands.json`, `libraries/bundled.json`, `public-packages.json`, and `locales/languages.json` and `locales/keys.json`, which the page needs to read the catalog of the language it starts in; the catalog itself is not hinted, as the HTML does not know the language). With them the browser asks for all of it at once. The page of `apps/viewer-ui` has none, as the desktop viewer reads it from disk. A URL given as `?url=` is read at once too, while the Library is indexed and the core loads, not when they are done. A test (`web.spec.js`) checks that the page reads what the hints name and that no script the page loads is left out.

## Serving

```bash
node apps/web/serve.mjs
```

serves `apps/web/dist/` at `http://127.0.0.1:8000/`, on this computer only; `--port N` takes another port, 0 any free one. It sends the MIME types the site needs and tells the browser not to cache, so that a rebuilt site and a changed sample are read anew. With the samples built, `http://127.0.0.1:8000/?url=samples/cases/04-hierarchy.sp` opens a netlist and its include.

### Solving with a solver you build

```bash
cargo build -p rnl-cli
node apps/web/serve.mjs --rnl target/debug/rnl
```

gives the page a Solve (F9, the Solve menu and the Solve view of the side panel, as in the desktop viewer) that runs the `rnl` at that path on every press: a change to the solver is seen by building `rnl` again, about a quarter of a minute for the solver and the command, and pressing Solve in the page that is open, without building the viewer or starting the server again. `RNL_SOLVER` names the command too; `--solver-config S` gives every solve those settings, as `rnl solve --solver-config` reads them, RNL named parameters such as `seconds=120` for a build that is slow without optimisation; the page's own Solve > Settings, drawn from the table of settings the service gives (`GET /rnl-solver/table`, `rnl solver-defaults --json`) and checked by it (`POST /rnl-solver/check {config}`, `rnl solve --check --json`, with the errors as an answer), are given to each solve after those (`config` in its request), and so is the time for the whole file (`timeall`, seconds, `rnl preview --timeall`); `respace: true` asks for Solve > Respace (`rnl preview --respace`). The path of `rnl` is the one server's: the page never names it.

The page asks the server that served it, at `rnl-solver`, and only on this computer's own address, so the published site, which has no such server, asks nothing and solves in the browser instead ([below](#solving-in-the-browser)). A solve sends the files the last build read, those of a manifest and its pool among them, with the text applied over them, to `rnl-solver/solve` ([`solver-service.mjs`](solver-service.mjs)); the service writes them into a directory of its own, runs `rnl preview` on the entry there as the desktop viewer does, with the formats set for files as the page read them (`formats`, each as `--format`) and reading nothing outside that directory (`--confine`: a file the netlist names elsewhere, such as an include by an absolute path, is not found, as in the browser), gives back the Document of the netlist as solved, with the constraints of its levels, and the report, and removes the directory. The request names the one level to solve (`level`, a title) or none for every level. With `"stream": true` the answer is lines of JSON, as the page asks for it: the events of the solve as `rnl preview --progress=json` tells them ([docs/solver-progress.md](../../docs/solver-progress.md)), each as it comes, then one line `{"result": {…}}`, or `{"error": …}` when the solve fails after its first event (one that fails before any is a status and an error, as without `stream`). Cancel drops the request, which stops the solver. It answers only the page of the server it is part of (the address and port of the request, the same origin, a JSON body), never takes an address from a request, and writes nothing but into its directory. A read-only file, such as a manifest's, is solved as any other; the drawing is fitted to the window when the result is shown. The solve is a preview, as in the desktop viewer: nothing is written where a file was read from, Close Preview shows the netlist as read (fitted too), and Save Solved Copy and the settings are the desktop's.

The Solve view lists the constraints of the netlist whether or not it is solved ([Constraints](../viewer-ui/README.md#the-constraints-of-a-solve)); a solve adds what became of each.

### Solving in the browser

A page that no development server serves solves by itself. `build.mjs` builds the solver's module beside the core's (`core/rnl_solver_wasm.wasm`, [`bindings/solver-wasm`](../../bindings/solver-wasm/README.md)) and writes `solver.json`, which tells the page that this build can solve; a build made with `--no-core` from a core built without `--solver` has none, and its page has no Solve. The module is loaded by the first Solve, not at the start: `solver-worker.js` fetches and compiles it in a module Worker of its own, so no one who only looks at a netlist pays for it and a solve, which takes up to the solver's time limit, blocks nothing of the page.

A solve sends the Worker the files the last build read, with the text applied over them, and how that build searched them: the Library's files (`pool`, its prefix and the texts applied over them), the PATH folders (`package_dirs`, `search_paths`), Use Standard Package (`include_std`), Auto Include (`auto_include`), format 2 unit `bindings` and `leaves` when applicable, which the solver's module reads as the build did ([`rnl_view::RequestFiles`](../../crates/rnl-view/README.md)), the formats set for files, and the one level to solve (`level`, a title) or none for every level. The Worker tells the events of the solve ([docs/solver-progress.md](../../docs/solver-progress.md)) as they happen, then gives back the Document of the netlist as solved and the report, as `rnl preview` does; the page shows them as the desktop's. **Apply Solve Result** on the preview banner copies solved text into unsaved memory buffers, closes the preview and highlights changed RNL lines in the netlist view. Cancel stops the Worker, and the next Solve starts another; nothing of the core's Worker depends on it. Solve > Settings is the desktop's dialog ([The solver's settings](../viewer-ui/README.md#the-solvers-settings)), drawn from the table of settings the solver's module gives (`table`, as `rnl solver-defaults --json`) and checked by it (`check`, as `rnl solve --check --json`); the settings kept in the page (`solve-config`, in the browser's storage for this site) are given to each solve as named parameters (`solver_config`), with the time for the whole file (`timeall`) and Solve > Respace (`respace`). Solve > Save Solved Copy As downloads the last solve shown, as the page writes no file where it was read: the netlist alone under its name with `-solved` when it reads no other file, else a ZIP of the files the solve wrote and read, in their places (`saveSolved` of `shells/web.js`). A solve finds the files the build found: an include from the Library and a subcircuit Auto Include takes from it are found in a solve too, as on the desktop. The development server's solve (`solver-service.mjs`) and the local viewer's give `rnl preview --request` and the program's own solve the same request.

## Deploying

The project site publishes it at <https://rich-netlist.github.io/rnl/viewer/>, with the samples, so that <https://rich-netlist.github.io/rnl/viewer/?url=samples/cases/04-hierarchy.sp> opens one. [`pages.yml`](../../.github/workflows/pages.yml) builds it with `--samples` whenever it, the page, the bindings, the crates, the standard library, the font script or the conformance corpus changes on `main`, and puts `dist/` at the site's `viewer/`, which the site's [page of the tools](https://rich-netlist.github.io/rnl/en/tools.html) links to ([`site`](../../site/README.md)).

Any static host serves the site: copy `dist/` as it is, at the root or under a path. It needs no server code and no special headers, only the usual MIME types:

- JavaScript (`.js`) as `text/javascript`: the page and the core's Worker are ES modules, which a browser runs only with a JavaScript type;
- `style.css` as `text/css` and the page as `text/html`;
- the core (`.wasm`) as `application/wasm`, so that the browser compiles it while it downloads; with another type it is compiled once downloaded;
- the web fonts (`.woff2`) as `font/woff2`.

The core's module Worker must come from the page's own origin, so `core/` stays next to the page. A netlist opened by URL from another origin can only be read when that server allows the site's origin with CORS headers.

## The frozen viewer for 0.3 files

The site keeps a second copy of the web viewer at <https://rich-netlist.github.io/rnl/viewer-0.3/>, which reads the files of RNL 0.3 as the viewer of that time did: its page, its core and its WebAssembly are those of a tag, not of `main`. [`pages.yml`](../../.github/workflows/pages.yml) checks the tag out beside the workspace (`FROZEN_VIEWER_TAG`, now `viewer-v0.5.3`), builds it there with its own fonts and its own cache of the WebAssembly, and puts it at `site/dist/viewer-0.3/`. The frozen viewer stays on that tag until the workflow explicitly changes it.

`freeze.mjs` adds a banner to the built copy (`node apps/web/freeze.mjs DIST --link ../viewer/`): `frozen-banner.js`, a bar over the top of the page that says it is the old viewer for 0.3 files and links the new one, in the languages of the interface and English. It is a script of its own, added to the built page and not to `apps/viewer-ui`, so the frozen page is the tag's, unchanged but for the bar; it follows the page's language (`lang` of the document and the `language-changed` event). `freeze.test.mjs` covers both.

## Browsers

The page keeps the browser baseline of decision 0008: Chromium 109, the last Chrome and Edge on Windows 7 and 8.1, and Safari 16; and Firefox from 114, the first with module Workers. It uses no newer feature, such as JSON import attributes, CSS nesting or `Array.prototype.toSorted`; it reads files through `<input type="file">`, a folder through its `webkitdirectory`, and dropped folders through `webkitGetAsEntry`, which all three have, and not through `showOpenFilePicker`, which only Chromium has. Its smoke tests pass in headless Chrome 155, and in Playwright's Firefox 155 and WebKit 26.6 ([Testing](#testing)).

## Testing

[`tests/viewer`](../../tests/viewer/README.md#the-web-viewer) smoke-tests the site in Chromium, Firefox and WebKit with Playwright: it builds the site with the samples, serves it with `serve.mjs`, and opens netlists by `?url=`, also by an address that redirects and at a server's root, files and a folder set on the file inputs, dropped files, a Latin-1 file, a missing include and one above the files opened, reads a served netlist again after it changed, and shows the About box. Each Document must be `rnl view`'s for the same files but for the paths that name them. [`viewer.yml`](../../.github/workflows/viewer.yml) runs them in CI.

## How it differs from the desktop viewer

- **Its own menu bar.** The page shows the menu bar of the command table itself ([`menubar.js`](../viewer-ui/README.md#modules)); Alt or F10 moves to it. File has Include File, Include Folder, Include Public Package and Open URL, and no Exit; Help has Desktop Viewer; F5 reads the document again rather than reloading the page; Ctrl+R toggles usage overlays.
- **File access.** A browser lets the page read only what the user chooses or drops, so included files must be chosen with the netlist, added to the pool, or be on the server of its URL. The desktop viewer reads any file by its path.
- **Reload.** A file chosen with Open File or Include Folder cannot be read again once it has changed; open it again, or drop it, which Reload reads anew.
- **Solve** (decision 0010) is solved natively in the desktop app. The web viewer solves in the browser, with the solver as WebAssembly in a Worker of its own ([Solving in the browser](#solving-in-the-browser)), or, from a development server that runs an `rnl` of its own, with that ([Solving with a solver you build](#solving-with-a-solver-you-build)). An embed does not solve. The Solve view lists the constraints of a netlist, as the desktop's does.
- **About** is a dialog in the page, and the document names the browser tab instead of the window.

## Embedding

Embed the canvas with `viewer/?embed=1`. Pan, zoom, double-click a subcircuit to enter it, and use
Backspace or the floating hierarchy path to return. Keys act only while the iframe has focus.
The canvas fills the iframe and preserves its centre when resized. A floating toolbar fits,
zooms in, zooms out, toggles the grid, switches the background between white and black, and toggles usages, group frames and current directions (kept in memory only); labels follow the browser's language when the project offers it, else English. Errors appear
on the canvas rather than in a dialog. Embedded preferences neither read nor write localStorage
or native settings. The ordinary web viewer and desktop viewer keep their usual behaviour.

| URL parameter | Values | Default | Meaning |
| --- | --- | --- | --- |
| `embed` | `1` | Normal viewer | Use the canvas-only web viewer. |
| `url` | Netlist URL | None | Open a file, with includes relative to its served URL. |
| `manifest` | Manifest URL | None | Open the files of an external manifest ([External manifests](#external-manifests)); not with `url`. |
| `level` | Subcircuit name | Automatic, as when opening normally | Initial level. |
| `background` | `light`, `dark` | `light` | Drawing background, as in View › Background; also colours the floating controls. |
| `grid` | `dots`, `lines`, `off` | `off` | Canvas grid. |
| `names` | `1`, `0` | `1` | Show names on hover (View › Show Names on Hover); the only display aid on by default in an embedded drawing. |
| `roles` | `1`, `0` | `0` | Show usage roles beside names on hover, as View › Show Roles on Hover. |
| `usages` | `1`, `0` | `0` | Show the usage frames, as View › Show Usages. |
| `currents` | `1`, `0` | `0` | Show the current directions, as View › Show Current Directions. |
| `origins` | `1`, `0` | `0` | Show instance and usage registration points, as View › Show Registration Points. |
| `flylines` | `1`, `0` | `0` | Show flylines between unwired connected parts, as View › Show Flylines. |
| `net-labels` | `1`, `0` | `0` | Show net names on the drawing, as View › Show Net Names. |
| `layout` | `1`, `0` | `0` | Show the layout table over the drawing, as Solve › Show Layout Table. |
| `skeleton-parts` | `1`, `0` | `0` | Show component and pin skeleton lines, as Solve › Show Component and Pin Skeleton Lines. |
| `skeleton-wires` | `1`, `0` | `0` | Show wire skeleton lines, as Solve › Show Wire Skeleton Lines. |
| `origin` | An exact origin, e.g. `https://example.com` | Any origin | Accept messages only from this origin and reply to it. |

Send object messages to the iframe's `contentWindow`, each with `rnl: 1`:

| `type` | Other fields | Effect |
| --- | --- | --- |
| `open` | `text` and `name` (e.g. `amp.sp`), `url`, or `manifest`; optional `requestId`, `packages` | Replace the netlist without reloading. The filename determines its dialect. |
| `level` | `name` | Display that level. |
| `fit` | None | Fit the drawing to the iframe. |
| `display` | `values`: object of display settings (`background`: `"light"` or `"dark"`; `grid`: `"dots"`, `"lines"` or `"off"`; booleans `names`, `roles`, `usages`, `currents`, `origins`, `flylines`, `net-labels`, `layout`, `skeleton-parts`, `skeleton-wires`) | Change one or more display settings at once on this page without saving a user preference. |
| `background` | `value`: `light` or `dark` | Change this page's drawing and floating controls' background without saving a user preference. |
| `grid` | `value`: `dots`, `lines`, or `off` | Change or hide this page's grid without saving a user preference. |
| `names`, `roles`, `usages`, `currents`, `origins`, `flylines`, `net-labels`, `layout`, `skeleton-parts`, `skeleton-wires` | `value`: `true` or `false` | Show or hide that single display aid on this page without saving a user preference (including legacy `usages` and `currents` messages). |

The iframe sends these messages to `window.parent`, also with `rnl: 1`:

| `type` | Fields | When |
| --- | --- | --- |
| `ready` | `version`, `features`, `maxOpenBytes`, `maxCommandBytes` | The page and WebAssembly core are ready for messages, once per page load. `features` lists `"requestId"`, `"packages"`, `"manifest"`, `"command"`, `"display"` and every display item name this build supports (`"background"`, `"grid"`, `"names"`, `"roles"`, `"usages"`, `"currents"`, `"origins"`, `"flylines"`, `"net-labels"`, `"layout"`, `"skeleton-parts"`, `"skeleton-wires"`). |
| `loaded` | `name`, `levels` (names), `level` (current name), `errors`, `warnings`, `violations` (counts; a violation, a statement about the circuit that does not hold, fails nothing, so an open with violations is successful), optional `requestId` | Each successful open. |
| `level` | `name` | The current level changes, including mouse and keyboard navigation, and after an open. |
| `error` | `message`, optional `requestId`, `reason` | A file cannot be fetched or built, has errors, or a requested level does not exist. |

Wait for `ready` before sending commands. The initial `url`, when supplied, opens after `ready`.
When several `open` requests overlap, only the latest result is displayed or reported; late reads
and errors from older requests are discarded. A replaced request with `requestId` receives one
`error` with its own ID and `reason: "superseded"`; legacy requests without IDs stay silent.
A URL-backed drawing offers **Open in RNL Viewer ↗**
in a new tab with the same URL minus `embed`; opening text hides this link. `level` in the URL
applies to the initial file. Later opens use the normal automatic choice unless sent a `level` message.

This minimal example switches two netlists without fetching across origins and toggles layout and skeleton guides when the embedded viewer advertises `"display"` in `ready.features`:

```html
<button id="rc" disabled>RC</button>
<button id="divider" disabled>Divider</button>
<label><input id="guides" type="checkbox" disabled> Layout &amp; skeleton</label>
<iframe id="rnl" title="RNL circuit" style="width:100%;height:360px;border:0"></iframe>
<script>
  const frame = document.getElementById("rnl");
  const guides = document.getElementById("guides");
  const viewer = new URL("https://rich-netlist.github.io/rnl/viewer/?embed=1");
  viewer.searchParams.set("origin", location.origin);
  const examples = {
    rc: '* RC\nR1 in out 1k\nC1 out 0 1n\n* @RNL { #R1 @PLACE(0, 0); #C1 @PLACE(6, 0) }\n.end\n',
    divider: '* Divider\nR1 in out 1k\nR2 out 0 1k\n* @RNL { #R1 @PLACE(0, 0); #R2 @PLACE(6, 0) }\n.end\n'
  };
  for (const [name, text] of Object.entries(examples)) {
    document.getElementById(name).onclick = () => frame.contentWindow.postMessage(
      { rnl: 1, type: "open", name: `${name}.sp`, text }, viewer.origin);
  }
  guides.onchange = () => frame.contentWindow.postMessage({
    rnl: 1,
    type: "display",
    values: { layout: guides.checked, "skeleton-parts": guides.checked, "skeleton-wires": guides.checked }
  }, viewer.origin);
  window.addEventListener("message", (event) => {
    if (event.source !== frame.contentWindow || event.origin !== viewer.origin || event.data?.rnl !== 1) return;
    if (event.data.type === "ready") {
      for (const name of Object.keys(examples)) document.getElementById(name).disabled = false;
      if (event.data.features?.includes("display")) guides.disabled = false;
      document.getElementById("rc").click();
    }
  });
  frame.src = viewer.href;
</script>
```

**Security:** set `origin` to the embedding page's exact origin (scheme, host and port, no path),
especially when embedding on another website. With it, only matching `event.origin` messages
are accepted, and replies use that same `targetOrigin`. Without it, any origin is accepted and
replies use `"*"`. Messages without `rnl: 1` are ignored. Replies contain the fields above
or the canvas command results described below. The parent should also check
`event.source`, `event.origin` and `rnl`.
Use an HTTP(S) server for the parent, rather than a `file:` URL with an opaque origin.

### Unified API and complete Viewer tabs

`?api=1&origin=EXACT_HTTP_OR_HTTPS_ORIGIN&token=RANDOM_TOKEN` enables the same protocol in the
complete Viewer, communicating with `window.opener` instead of the iframe's `window.parent`.
The token is a random 16–128 character alphanumeric/hyphen launch identifier, sent in every
message in both directions. Window identity and exact origin checks are shared with the existing
same-origin new-window mechanism. API tabs keep their connection for subsequent opens;
internal File › New Window still uses its existing one-use session handoff.

In both modes, `open` accepts optional `requestId` (a nonempty string of at most 128 characters) and
`packages: [{ name, version }]` (at most 64 exact `major.minor` versions). Packages are resolved
by exact name/version through the public catalog and verified with SHA-256 **before** building.
They enter the build's file pool, and successful complete-Viewer imports retain them in Library.
Package failures identify the name/version in an `error` carrying the request ID. Embedded
automatic resolution of missing `@USE-PACKAGE` dependencies remains available for legacy callers.
An `open` message may occupy at most **64 MiB (67,108,864 bytes) of UTF-8 JSON**, including its
text and metadata. Larger messages return an error naming the actual and maximum byte counts;
they are never truncated. Existing calls without the new fields, including the site's Logo
easter egg, keep their existing behavior.

`ready.features` advertises `requestId`, `packages`, `manifest` and `command`, plus `opener` in complete API mode and `display` plus the individual display-aid names (`background`, `grid`, `names`, `roles`, `usages`, `currents`, `origins`, `flylines`, `net-labels`, `layout`, `skeleton-parts`, `skeleton-wires`) in an embedded canvas; a page can check for them to know what the viewer it embeds supports.
`viewer-api.json` publishes the supported complete-Viewer features and size limits, using the
same constants as `ready`. Callers can check it to report an old complete Viewer promptly:
versions predating this API emit no `ready` at all. In a complete Viewer, an incoming `open`
asks before replacing unsaved or unapplied edits; refusal returns `reason: "declined"` with
the request ID. Replaced requests return `reason: "superseded"` once; stale results never commit.

The caller must synchronously call `window.open(url, "rnl-viewer")` in the click event, with no
`noopener` and no preceding `await`. A plain `<a target="_blank">` normally severs the opener.
Its page must omit COOP or use `Cross-Origin-Opener-Policy: same-origin-allow-popups`, rather
than `same-origin`; check for dependencies on cross-origin isolation before changing that header.
Reuse an already connected window without navigating it again, so its edit confirmation can run.
Netlist text is sent only by `postMessage`, never in the URL or to an upload service.

```js
let viewer, token;
const viewerUrl = new URL("https://rich-netlist.github.io/rnl/viewer/");
const sendOpen = () => viewer.postMessage({
  rnl: 1, type: "open", token, requestId: crypto.randomUUID(),
  name: "circuit.sp", text: currentCompletedExport,
  packages: [{ name: "analog-canvas-extensions", version: "0.1" }]
}, viewerUrl.origin);
window.addEventListener("message", event => {
  const m = event.data;
  if (event.source !== viewer || event.origin !== viewerUrl.origin || m?.rnl !== 1 || m.token !== token) return;
  if (m.type === "ready") {
    if (!["requestId", "packages", "opener"].every(f => m.features?.includes(f))) {
      showError("Viewer version too old"); return;
    }
    sendOpen();
  }
  // Match loaded/error by requestId; clear that request's timer and show errors.
});
openButton.onclick = () => {
  if (viewer && !viewer.closed) { viewer.focus(); sendOpen(); return; }
  token = crypto.randomUUID();
  viewerUrl.search = new URLSearchParams({ api: "1", origin: location.origin, token });
  viewer = window.open(viewerUrl, "rnl-viewer");
  if (!viewer) showError("Allow pop-ups and retry");
};
```

Enable the button only when the current export is complete. Production callers also check
`viewer-api.json`, track readiness and request IDs, and report timeout/closed-tab failures.

#### Running Viewer commands over postMessage

When `ready.features` includes `"command"`, the connected opener or iframe parent can send a
`command` using its existing source, origin and token rules. This example runs a command
in the complete Viewer.

```js
const requestId = crypto.randomUUID();
viewer.postMessage({
  rnl: 1, type: "command", token, requestId, command: "toggle-minimal"
}, viewerUrl.origin);
```

Both `requestId` and the command ID in `command` are required strings of 1–128 characters.
Include `args` as an object when the command takes arguments. An omitted `args` is equivalent
to `{}`. The message may occupy at most 1 MiB of UTF-8 JSON, the size advertised by
`maxCommandBytes` in both `ready` and `viewer-api.json`.

A valid message returns `{ rnl: 1, type: "result", requestId, ...answer }` with the
[agent API's result](../viewer-ui/README.md#the-agent-api). The complete Viewer also
returns its launch token. A protocol error returns `type: "error"` and `reason: "invalid"`.
The error includes the request ID only when it is valid. A command sent while an API
`open` is in progress returns `ok: false, reason: "busy"`. A result with
`waiting: true` gives the dialog the person needs to answer in the Viewer.

- **Complete Viewer.** Use the current Viewer commands available to an agent that take no
  local path. **Download File** (`save`) returns `refused` over this channel.
- **Embedded Viewer.** Use `fit`, `zoom-in`, `zoom-out`, `toggle-grid`, `toggle-usages`,
  `toggle-currents`, `descend` and `ascend`. `descend-new-window` returns `refused`. Other IDs
  return `not-found`. Use the existing `display` message for temporary display settings.

Clients can continue sending the version 1 `open`, `fit`, `level` and `display`
messages documented above.

**CORS:** `open` with `url` uses the same fetch/include behaviour as `?url=` and can read only
servers that permit the viewer's cross-origin requests. Relative URLs resolve against the
viewer page, not its parent. For cross-origin examples, prefer `text` plus `name`: the parent
fetches or holds the text and sends it directly. Text opens have no sibling include files.

[`embed-demo.html`](embed-demo.html), published beside the viewer at
[`/rnl/viewer/embed-demo.html`](https://rich-netlist.github.io/rnl/viewer/embed-demo.html),
switches three conformance examples and the site's five-transistor OTA through this interface.
Build with `--samples` to include those files.

The same build also publishes `samples/brand/rnl-logo.sp`, with real RNL `@TEXT` annotations:
a large **RNL**, followed on its lower right by “logo by RNL”.
The canonical brand source used for icons stays text-free. On the project homepage, clicking
the large logo replaces the static logo with a short embedded viewer in that same
row, keeping the following content in place. The static logo is this same drawing without
“logo by RNL”, drawn by the core from the same source and caption (`site/render-logo.py` reads the
caption from this file) with its text as outlines of the same Noto Sans SC Bold, so it looks the same on
every machine; its viewBox is the painted bounds of the viewer's whole drawing, and with the
2px fit margin of the viewer (and the 1px border of the frame's panel) the frame replaces it in the same place and size. The frame is up to 640px wide and fills the available
width on narrow screens.
Closing with × or Escape restores the static logo
and keeps that iframe for the next click; theme changes reach it through the `background`
message. No viewer files are requested until the first click.

For embeds at most 180px tall, fitting uses the painted paths, strokes and text ink after fonts
load, excluding the renderer's paper margin and empty font ascender/descender space. A 2px fit
margin keeps these short drawings large. The floating controls run horizontally, appearing on
hover or keyboard focus.

## Structure

| Path | Content |
| --- | --- |
| `build.mjs` | Builds the core and assembles the site in `dist/`. |
| `serve.mjs` | Serves `dist/` on this computer, and with `--rnl PATH` the page's Solve through `solver-service.mjs`. |
| `solver-service.mjs` | The solver service of the development server: runs `rnl preview` on the files a solve sends. |
| `solver-worker.js` | The Worker of the solver as WebAssembly, which the page starts at its first Solve ([Solving in the browser](#solving-in-the-browser)). |
| `freeze.mjs`, `frozen-banner.js` | The banner of the frozen viewer for 0.3 files, which the site keeps at `viewer-0.3/`. |
| [`../viewer-ui/shells/web.js`](../viewer-ui/README.md#the-shell) | The web shell: opening files, a folder, a URL or what is dropped; reading only the files a document needs, with `collect`; building in the core's Worker; the About box; a web page in a new tab. |
| [`../viewer-ui/dialog.js`](../viewer-ui/README.md#modules) | The dialogs the web shell asks with: which netlist, which address, About. |
| [`../../bindings/runtime-wasm`](../../bindings/runtime-wasm/README.md) | The core as WebAssembly, and the modules that run it in a Worker and collect the files a document needs. |

[`web.yml`](../../.github/workflows/web.yml) builds the site with the samples on Linux, checks every script with `node --check`, and checks that the site is served with the right types.

See the [roadmap](../../docs/roadmap.md) for planned work.

A missing named USE-PACKAGE keeps the core error and starts a background public-catalog lookup, independently of Auto Include. Only explicit package references qualify; missing symbols and subcircuit definitions never trigger package guesses. One confirmation lists the available packages and adds them to Library only after approval, rebuilding applied text while preserving pending edits. Catalog requests (including configuration/body download) abort after ten seconds; offline failures leave normal viewing/editing and the manual Include hint available. Offers wait until editing and other dialogs finish, are cancelled on navigation, and remember a dismissal for that opened source. Version selection follows the core: exact first, the nearest compatible newer stable version, or the newest when unpinned. Series 0.x require an exact version. Public extensions such as `analog-canvas-extensions` are not built in.

File > Download File (Ctrl+S) downloads the editor's current snapshot, which clears its unsaved mark without changing the browser's original File/URL. Build overlays use a separate source baseline, so Download before Apply, later Library rebuilds and repeated editing keep downloaded edits. Native saves update that source baseline because they write the file. Typing while a save is pending remains unsaved after the earlier snapshot finishes.

File > Download Project opens the [project review dialog](../viewer-ui/README.md#review-a-project-zip) and exports one `<entry>.zip` with `rnl-project.json` and the selected eligible files by their paths: required entry and dependencies (including visited format 2 bound units' pool, relative and `searchPaths` dependencies), plus any kept optional extra files, included public packages, loaded include files and the separate `temporary/` clipboard source, but never unrelated format 2 libraries, mismatched comment sidecars, or built-in standard packages. Current editor text is captured before opening the dialog, including pending changes, without applying it or marking it saved; other files retain their original bytes. Before asking for a destination, the Viewer verifies the final selected bytes against reopening conflicts and keeps the dialog open on a conflict. Browsers that support [showSaveFilePicker](https://wicg.github.io/file-system-access/#api-showsavefilepicker) ask for the ZIP destination; others use the browser's ordinary download. An unreadable file stops the export, and the error names it.

### New windows and navigation keys

E/Enter opens a selected subcircuit; Ctrl+E/Backspace goes up. Shift modifies every circuit navigation to open its target in a new viewer; Shift+E/Shift+Enter explicitly opens the selected subcircuit in a new viewer. File › New Window copies the current level, selection, saved settings and Library. Library file clicks keep the Library visible. Ctrl+Q toggles editing using physical Control on macOS too; exiting applies, Ctrl+Enter applies and exits, and Edit › Discard Changes (Ctrl+Shift+Backspace) drops pending text after confirmation while keeping applied unsaved edits. See the [shared navigation/session contract](../viewer-ui/README.md#navigation-and-new-windows).

New windows are same-origin browser tabs. The ready/session postMessage exchange transfers local files, the pool and applied text; pop-up blocking is reported. Pending editor text stays in the original tab.
