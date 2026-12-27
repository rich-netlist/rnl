# desktop

On Windows, the main window first paints **RNL Viewer** and the version using a native child
control, before WebView2 is created. After its first paint, the HTML page takes over in that window, with
the same size, position and HWND; there is no separate startup window.

RNL Viewer, a small desktop application that opens a netlist and draws it. It can edit the text and apply the changes, solve the netlist as a preview and save a solved copy; it writes a file only when you have edited it and choose Save ([decision 0011](../../docs/decisions/0011-viewers-edit-the-text-and-write-only-what-the-user-saves.md), [0010](../../docs/decisions/0010-desktop-viewer-solves-as-a-preview.md)). As opened, objects without a position are not drawn, as with `rnl render`.

- **Drop netlist files from Explorer onto the window** to open them, with the same unsaved-edit confirmation as Open File. Several files offer a choice of which to open. Native file drops show the dashed drop border and retain absolute paths, so relative includes still resolve. Supported extensions are `sp`, `spi`, `spice`, `cir`, `ckt`, `net`, `netlist`, `inc`, `lib`, `scs` and `rnl`, without regard to case; directories and unrelated files are ignored.
- **Windows file associations:** the NSIS and MSI installers register those extensions in Open With and Default Apps. **File > File Associations...** explains how to select RNL Viewer and opens Windows Settings. Windows 10/11 requires the user to confirm the default application; installation, updates and removal preserve existing defaults. With the standalone EXE, use Explorer's Open with > Choose another app, browse to the executable and choose Always. Uninstalling removes the installer's registration.

- **File › Open File** (Ctrl+O) opens a SPICE netlist, a Spectre netlist (`.scs`) or a package file (`.rnl`), or a library's manifest (`rnl.json`, `<name>.rnl.json`, `rnl.lib.json`, `<name>.rnl.lib.json`, `rnl-library.json` or any other JSON known by its content; the file picker lists library manifest patterns alongside netlists without showing ordinary JSON files), which opens the library ([Libraries read in place](../web/README.md#libraries-read-in-place-format-2)); **File › Open Library Folder** opens the library's folder directly. The file can also be given on the command line, where `--remote-debugging-port=PORT` opens the DevTools port of the app's WebView on 127.0.0.1, as in Chromium, for tests. **File › Reload** (F5) reads it again, keeping the level, the view and the selection. A file of the netlist shown that changes on disk is told of, with F5; with **File › Reload Changed Files Automatically** (a check item, off by default, kept in the settings) it is read again at once, as F5 reads it, for a netlist another program writes while it is shown. Not over changes not saved or not applied, which it would lose, nor over a solve's preview: then the note says so.
- **File › Load from Clipboard** (Ctrl+Shift+V) shows the clipboard's text, with what it will be read as: a SPICE netlist, a Spectre netlist or a package, as guessed from the text or as you choose. **Load** opens it as `clipboard.sp`, `.scs` or `.rnl`, with files from the pool and PATH available; Reload builds the same text again. The app reads it as it reads a file, from the text held (reading.rs).
- The drawing shows one level at a time; the hierarchy path to it is above it (see below). It comes from the same runtime and renderer as `rnl render`, with the bundled standard packages. Drag with the left or middle button to move the view; scroll to zoom around the pointer. **View › Fit to Window** (F, or double-click) shows the whole level. Resting the pointer on an instance or a net shows its name beside it (**View › Show Names on Hover**, on to begin with). A click on a label selects the instance or net it is attached to, and the selected object's labels are marked; a click on several objects at once, such as a wire over a symbol, opens a list of them beside the pointer to choose from, with the mouse or Up, Down, Enter and Escape.
- **View › Minimal Mode** (**M**) fills the window with the drawing. The floating controls provide navigation, fit, zoom, background, and solve. **Full Viewer** restores the panels. Use `--minimal` to start in this mode in either the window or serve mode. macOS keeps the system menu in the desktop bar.
- **A light grey grid can lie under the drawing**, off to begin with like the other display aids, dots at every unit of the scene when shown, where pins usually are. **View › Grid** shows it as dots or lines, or hides it (G shows and hides it), and shows the axes through the origin; **Grid Settings** also sets its spacing, Auto (1 unit) or a number of units, and how often a line is a darker major one. Zoomed out, it keeps its points at least 10 pixels apart by taking 2, 5, 10, 20, 50 ... units instead. It is only a view aid: clicks, fitting and the drawing ignore it. The settings stay for the next start, and the status bar shows where the pointer is on the drawing, in units with y up.
- The side panel starts with Library, followed by the document views. **Netlist** shows the netlist and the files it includes, with RNL and the host statements highlighted. Below it, the **Problems** list shows the errors, warnings and hints; clicking one shows its line. Line numbers are coloured where a line has a diagnostic. **Hierarchy** shows the subcircuit instances as a tree under the top level, below it, in a group *Not called from the top level*, the subcircuits that no chain of instances from the top level reaches, each with the subcircuits it calls, and below that every subcircuit by name, grouped by initial, with a search box; the top level is always first. When the top level has no objects at all and the netlist has such subcircuits, as with a library, or a testbench defined and never instantiated, the document opens on the first of them that has something to draw, and the status bar says so ([the page](../viewer-ui/README.md#subcircuits-that-nothing-calls)). Picking a subcircuit in either opens its drawing, and both mark the one open: picked in the index, the subcircuit is the start of the path above the drawing; picked in the tree, the path comes from the top level down to that instance. **Not drawn** lists the objects of the level shown that have no position, so that nothing draws them yet: each with its symbol, the nets at its terminals and its name, loaded a part at a time as the list is scrolled, and searched by name. Picking one shows its statement in the netlist, where the statements of these objects are greyed ([the page](../viewer-ui/README.md#the-objects-not-drawn)). The side panel folds (View › Netlist Panel, Ctrl+B), so does the problems list (View › Problems, Ctrl+Shift+M), and the borders between the parts can be dragged within limits.
- **Selection follows an instance or a net between the drawing and the text.** Clicking a symbol (anywhere in its box) selects its instance; clicking a wire or a pin selects the net, and clicking a ground or port symbol selects the net it stands on. The text then marks the instance's statement and every place that names it: its name, the nodes of a net in the statements and subcircuit headers, and the `#name` and `&net` references in the records. A terminal reference such as `#M1:d` belongs to both: its `#M1` to the instance, all of it to the net at the terminal. The other way round, clicking an instance's statement or a node in the text selects it on the drawing, switching to its level if needed. Clicking an empty place or pressing Esc clears the selection.
- **A selected subcircuit instance can be opened.** It is marked in its own colour, with an open badge on the corner of its box. Clicking the badge, double-clicking the instance (on the drawing or in its statement), pressing E or Enter, or Edit › Open Subcircuit shows the subcircuit's drawing.
- **While a subcircuit is drawn, the text outside its definition is dimmed**, from its header to its `.ends`, in its file and in the others. Going down into it, or picking it in the hierarchy, brings the start of its definition to the top of the text; going back up shows the statement of the instance it was left through. A name picked in the text leaves the text where it is.
- **The bar above the drawing shows the hierarchy path to the level shown**, such as `04-hierarchy.sp › amp X2`: from its start, the top level or a subcircuit picked in the index, a segment for each instance gone down into, naming its subcircuit with the instance beside it. Clicking a segment goes back to its level; the button on the right of the bar, Ctrl+E or Backspace, or Edit › Up to Parent Level goes back one level, and at the start of the path there is none to go back to. A level comes back with the instance it was left through selected and the view as it was left; each path to a subcircuit keeps a view of its own. Selecting an object of another level in the text cuts the path back to that level, or starts it there. Reload keeps the path while its instances are there. In a narrow window the levels between the start and the level shown go behind an ellipsis, which lists them.
- **Statements that do not take effect have a soft background** in the text: rose for those that failed with an error, cream for those overridden in a conflict (7.5): dropped in the order of 8.5, or a symbol that loses to later statements on every object. Only the failing part of a pipe is marked. The *Failed statements* box above the text turns the marking off and on. Statements in styles that later ones override property by property are not marked.
- The status bar shows the selection, what the shown level lacks without a solver (objects without a position, which a click shows in the Not drawn view, and constraints that need a solver or could not be checked), the solve under way or the last one, where the pointer is on the drawing, and the zoom.
- **Solve › Solve** (F9) solves the netlist shown, with what it includes, as `rnl solve` solves it: read without its records of the solver (`--no-generated`), with the solver's options as Solve › Settings set them, the defaults of `rnl solve` until then. It runs on a thread of its own, so the window stays usable; the status bar shows the level being solved, with a **Cancel** button. The result is drawn as a **preview**: the texts the solve would write are held in memory over the files, the bar above the drawing says *Solved preview: the files are unchanged*, and nothing is written. **Apply Solve Result** on the preview banner copies solved text into unsaved memory buffers, closes the preview and highlights changed RNL lines in the netlist view without touching disk until you choose **File › Save**. A file that is read only is solved as any other, and the drawing is fitted to the window when the result is shown. **File › Reload** (F5), or Solve again, solves again; **Solve › Close Preview**, the button beside that note, or opening a file, shows the file as written. **Solve › Use Outdated Layouts** lets you inspect layouts solved for an earlier circuit without saving the toggle. **Solve › Settings** sets the options of the solver in a dialog: the time limit of each level's resolution, the tolerance, the grid, the work of the router, whether to seek every conflict group of the facts of priority low, and the objectives, which it ranks the placements by: their order, which are on, and which share a level with what weight and tolerance. Moving an objective up or down changes which counts first. The dialog says that the priority of a constraint (low, normal, high) is written in the netlist, not set here; **Restore Defaults** sets the solver's own defaults, and the settings stay for the next start ([the page](../viewer-ui/README.md#the-solvers-settings)).
- **The Solve view of the side panel** has the solve's report while a preview is shown: per level, the facts that failed, those discarded with the groups of facts they conflict with, those left undecided within the time limit and those kept, the statements whose facts took part in discarding, and the solver's errors, warnings and notes. Clicking a line shows it in the netlist, as a problem does.
- **Solve › Save Solved Copy As** (Ctrl+Shift+S) saves the files the solve would write where you choose: one file, offered as `NAME-solved.EXT` beside the netlist, for a netlist that reads no other file; otherwise a folder, which gets the files solved and the other files read in their places relative to the netlist, as `rnl solve -o DIR` writes them. A place that would replace a file that was read, the netlist itself or any file it includes, is refused.
- **Edit › Edit Text** (Ctrl+Q) switches the netlist view to edit: a text box for the source file selected through the hierarchy or Problems, with line numbers and no highlighting. A change is shown as *Changes not applied yet*, and a dot on the top-file button marks unsaved changes in any source. Clicking that filename returns to the root source. Plain-clicking a resolved `.include` link navigates the Netlist pane in context with a clickable return path bar without leaving the drawing or solved preview; Shift-click opens the included file independently in a new window. **Edit › Apply and Exit Editing** (Ctrl+Enter, or the button above the text) builds the netlist again from the texts in memory, over the files on disk, and draws it and checks it as opening them would: the drawing, the problems and the hierarchy are made again, keeping the level, the view and the selection. Exiting editing also applies pending changes, and applying exits editing. **Edit › Discard Changes** (Ctrl+Shift+Backspace, button **Discard and Exit Editing**) confirms before dropping pending changes and exiting, keeping previously applied unsaved changes available to Save. Entering and exiting preserve the first visible text line. Nothing solves itself: **Solve** is a separate step, of the text applied. While a solve is shown as a preview, **Edit Text** edits the files as written, not the solved text: the preview stays as it was, its badge saying that the edits are not in it, until the changes are applied, and then the viewer asks *Solve the netlist again with these changes?* Yes (the default, which Enter chooses) applies them and shows a new preview of the same kind (Solve or Respace, one circuit or all); No applies them and closes the preview; Cancel goes on editing. **Solve** (F9) while the text is edited applies it and solves, without asking.
- **Comments and comment files** (spec 2.10): the Comments panel (key `8`), **Edit › Comment on Selection** and mark tools (`B` sketch pen, `X` sketch eraser, `R` rectangle, `A` arrow, `P` point) write new comments into a separate companion comment file (such as `<source>.comment.rnl`) by default while keeping the active subcircuit level. Changes write to disk as posted (or join unsaved edits if the file is dirty; read-only files offer **Save As**), multiple floating comment cards stay open independently per drawing, `Ctrl+S` / `Cmd+S` still triggers **Save** while a comment card has focus, and new comments during a solved preview join the active file's unsaved edits. Closing the preview keeps them without applying the solved layout. The viewer watches the active netlist's folder for new comment files, and **File › Open Comment Files Directly** opens the default or sole comment file automatically ([Comments and comment files](../viewer-ui/README.md#comments-and-comment-files)).
- **File › Save** (Ctrl+S) writes the files with changes not saved where they were read from, in the encoding and with the line ends each had (a file that is not UTF-8 stays Latin-1; text it cannot hold is refused, and the message asks for explicit UTF-8 conversion); no other file is written. **File › Save As** writes the netlist that was opened, the first tab, under a name you give, and opens that file; included files are saved where they are with Save, and Save As waits until they are. A file that is read only, such as a bundled package, is never written by Save: Save asks where, as Save As does, and the file written is the netlist from then on. A text from the clipboard has no file: Save and Save As ask where, and the file written is the netlist from then on. The window's title has a dot while changes are not saved, and **opening another file, File › Reload and closing the window** ask first to save them, leave them unsaved or go no further. A file is replaced whole or not at all, never emptied first, and keeps its owner, group, mode and other names (a rename of a new file over it where that changes nothing else; in place, never truncated first, where it would: [decision 0011](../../docs/decisions/0011-viewers-edit-the-text-and-write-only-what-the-user-saves.md)). Before it writes, Save looks at each file on disk: one that is no longer what was read, because another program changed it or took it away (compared as the core reads it, so another program's change of the line ends or the byte order mark does not count), is not written, nor are the others, and a dialog asks: **Overwrite** writes the text in the viewer over it, **Reload** reads the files again and drops the changes made in the viewer, **Cancel** leaves everything as it is.
- **Show comments** (on `main`, after Viewer 0.7.1) sits below **Show current directions** on the right canvas toolbar and mirrors **View › Show Comment Marks**. Turn it off to hide marks, thread bubbles, floating cards, draft marks and the sketch toolbar. Turn it back on to restore open cards and drafts. Selecting a thread in Comments, starting a comment or choosing a drawing tool also turns it back on.
- **File › Export Image › Export SVG / Export PNG** saves the whole current level on the chosen paper, including visible usages and current directions. The save dialog suggests the filename, adding the level title for a subcircuit. The SVG embeds the fonts it uses. The browser renders the PNG from that SVG at up to twice its size (at most 16384 pixels a side). During a solve preview the core rebuilds the preview layout with any comments posted since the solve.
  - On `main`, menu exports and the agent commands `export-svg` and `export-png` follow **Show comments**, thread status and visible colour layers by default. Viewer 0.7.1 omits comments by default.
  - The core draws marks and thread counts over the schematic. Exports omit floating cards, unposted drafts, selection, hover and grid. See [comment export options](../viewer-ui/README.md#exporting-comments) for overrides.
- **File › Save Project** captures drafts and resolves dependencies from the original library context (including pool, relative and `searchPaths` files read by reachable visited format 2 bound units), then opens a review dialog listing every file in the ZIP with all eligible files selected by default, highlighting **Extra files** and **Clipboard content** for optional per-export exclusion while locking the entry and required dependencies. Unedited files keep their original disk bytes, each PATH directory's files go under `PATH/<n>-<name>/`, and the Viewer checks the final selected archive in memory for reopen conflicts before writing `rnl-project.json` and the ZIP (blocking shadowing/redirection or ambiguous bindings while keeping the dialog open to adjust or cancel). Portable format 1 ZIPs do not encode every format 2 binding; unvisited bound units and aliased bindings may still require the original format 2 library. **File › Open Project** asks for a folder to put a project's files in, starting where the archive is, and asks before replacing files there; the project's files become the Library's, its formats hold in this window, and its entry opens at its level. Save Project then offers the archive it opened. Opening a project does not change PATH. The web viewer reads and writes the same archives ([Projects and manifests](../web/README.md#projects-and-manifests), [Review a project ZIP](../viewer-ui/README.md#review-a-project-zip)).
- **File › Save Changes Using UTF-8**, **File › Save As UTF-8**, and **Solve › Save Solved Copy As UTF-8** explicitly convert the files being written to UTF-8, normally without an encoding BOM. If the text begins with U+FEFF, a separate encoding BOM protects that character from removal when reopened; the same exception applies to newly inserted leading U+FEFF in an ordinary UTF-8 save. Save Changes Using UTF-8 applies to unsaved edits; use Save As UTF-8 to convert an unchanged netlist. Ordinary save commands preserve the source encoding, including Save As even over an existing destination with a different encoding. The CLI and desktop use the [same codec and refusal policy](../../docs/output-encoding.md).
- **Help › Check for Updates** looks on GitHub for a newer release of the viewer when it is chosen, never by itself ([Checking for updates](#checking-for-updates)).

Large netlists show reading, parsing and display stages with an indeterminate bar. The Netlist
read view renders a viewport of large files; Edit > Find in Netlist (Ctrl+F) and copy still use the
complete text. File and edit-mode changes keep the first visible line. See the shared
[large-netlist behavior](../viewer-ui/README.md#loading-and-large-netlists).

## File pool and search paths

The first sidebar tab, **Library**, groups the session's searchable files. Opening a file with Open File, a drop, the command line (desktop), or `?url=` (web) also adds it to **Files**, without duplicates. **Include File** adds selected netlists or `.rnl` packages; **Include Folder** adds the files with netlist/package extensions (`sp`, `spi`, `spice`, `cir`, `ckt`, `net`, `netlist`, `scs`, `inc`, `lib`, `rnl`, and Verilog-A's `va` and `vams`, the suffixes the core lists) of the folder and of up to 8 levels of folders below it, up to 2000 files, preserving their directories; nothing hidden is added, and no folder is entered through a link (`rnl_files::walk`, as the local viewer adds them). Click a pooled file to open it. Under the file opened, the files its netlist includes that are not in the Library are listed in grey: click one to open it as its include link in the text does (in the context of the netlist that includes it where the viewer reads the file shown alone), and **Add to Library** adds it to **Files** as Include File would, after which it has a row of its own. **Exclude** removes it from the search pool, without deleting the file or closing an already open document. Pool changes rebuild the current document while keeping edited text and the view; edits not yet applied remain unapplied.

Built-in standard packages, the series 0.4 that the core bundles, are in the initially collapsed **Built-in** group, with **read only** badges. They can be opened and edited, but never saved over, and cannot be excluded. The pool itself lasts for this viewer session. Files starts expanded; group collapse state lasts only for this session, and a newly added file expands Files. Matching root-file rows are highlighted across all groups; selecting an included Netlist tab does not change that highlight.

Clipboard text occupies one separate **temporary · not searched** row above the groups. It never enters include/package lookup. Click it to return to its last applied text; unapplied edits follow the usual file-switch confirmation. The next paste replaces this slot, and closing or reloading clears it.

Relative references are tried first. For a bare include filename only, a missing relative file falls back to the pool, then the desktop's PATH directories in their displayed order, `DIR/NAME` in each (not a file of that name in a version folder or a sub-folder, unless the directory was added with its sub-folders, each of which is then a directory of PATH); a hint names the selected file. A path containing directory components does not use include fallback. Packages referenced by name search the pool, then PATH, then bundled packages. Version selection still follows 16.2: an exact version, or the specified compatible/newest version; copies of the same version follow search order. Thus a user's `rnl-std` can override the built-in copy (16.3).

Within each package directory, `<name>.rnl` is preferred, then `<version>/<name>.rnl`, then other `.rnl` files (including version directories); a package of a later directory never comes before those of an earlier one, whatever its file is named. The local viewer searches its PATH folders by this order too, and `rnl --path` the folders it names. Every candidate's `PACKAGE` header is checked. A conventional filename with the wrong package name or no valid header produces a warning. A different filename is valid; filenames are a tool search preference, not a language requirement.

Between Files and Built-in, each ordered PATH directory has its own initially collapsed group. **Add PATH…** adds one; its header can move it up/down or remove it. Expand it to see direct `.rnl` files and those in one version-number subdirectory, or a directory error. **Add PATH with Sub-folders…**, and File › Add Folder to PATH (with Sub-folders)…, add a directory with all its sub-folders, depth first and by name, as if each followed it in PATH (hidden folders, links and version-number folders aside); its group says *with sub-folders* and lists their files too, and `search-paths-subfolders` keeps which entries were added so. At most 500 sub-folders of one entry are searched; past that the group says so, and deeper folders can be added as entries of their own. Adding a known directory with sub-folders marks it; removing an entry forgets the mark. Opening a row also adds it to Files. Groups rescan whenever Library is shown or PATH changes; these are the same persisted settings used for opening, applying edits, reloading and solving, including clipboard documents. This does not modify the system environment's PATH.

All viewer settings (including Solve › Settings, grid, hover names, sidebar state/sizes, search paths and the parse format chosen for each file in Library, `file-formats`, by path, in lower case on Windows and macOS) are stored in `settings.json` under Tauri's `app_config_dir()`: normally `%APPDATA%/io.github.rich-netlist.viewer` on Windows, `~/Library/Application Support/io.github.rich-netlist.viewer` on macOS and `~/.config/io.github.rich-netlist.viewer` on Linux. The exact path is displayed at the bottom of Library. On first startup without this file, known settings are migrated from the WebView's localStorage; successful migration removes those legacy keys. Later starts use the file. A malformed or unreadable settings file is reported and preserved, rather than overwritten. Saves replace the file through a temporary file. File pool entries are not persisted.

## Running

Download the files from a [viewer release](https://github.com/rich-netlist/rnl/releases?q=viewer-v), or the [tools page](https://rich-netlist.github.io/rnl/en/tools.html#desktop). Windows x64 has the NSIS installer, MSI and portable executable described below; run the installer or the portable `.exe`, and verify downloads against `SHA256SUMS.txt` with `Get-FileHash FILE` in PowerShell. Windows 10 and 11 normally include WebView2; where it is missing for the portable executable, download the runtime from [Microsoft](https://developer.microsoft.com/microsoft-edge/webview2/). The files are unsigned: if SmartScreen warns, choose **More info › Run anyway**.

Linux x86_64 packages start with 0.1.2. They are built and tested on Ubuntu 22.04, the minimum supported Ubuntu; newer Ubuntu versions are supported too. Other distributions need compatible glibc and WebKitGTK 4.1. AppImage bundles most dependencies but cannot make an older glibc compatible. Replace `X.Y.Z` below with the downloaded version:

```bash
chmod +x RNL-Viewer-X.Y.Z-linux-x86_64.AppImage
./RNL-Viewer-X.Y.Z-linux-x86_64.AppImage
# Without FUSE, extract and run instead:
./RNL-Viewer-X.Y.Z-linux-x86_64.AppImage --appimage-extract-and-run

# Debian/Ubuntu: apt installs the required system libraries too.
sudo apt install ./RNL-Viewer-X.Y.Z-linux-x86_64.deb
rnl-viewer # or choose RNL Viewer in the application menu
sudo apt remove rnl-viewer

# Download SHA256SUMS.txt beside the package(s) to verify them:
sha256sum --check --ignore-missing SHA256SUMS.txt
```

Both Linux formats accept a netlist path after the executable, or **File › Open File** after launch. The AppImage needs no installation; remove that file to uninstall it. macOS installation is described below under macOS downloads and installation.

From the repository root:

```bash
cargo run --manifest-path apps/desktop/Cargo.toml -- tests/conformance/cases-0.4/from-0.2/03-five-transistor-ota.sp
```

Local development builds optimize the RNL runtime, host readers, viewer model and renderer at
level 2 while keeping the desktop shell in the development profile. Large hierarchies otherwise
spend seconds interpreting their circuits even when the Library's definition index is already warm.
Release builds retain their usual profile.

The viewer reads the file shown alone, in the context of its entry, as the web viewer does: the outline of the whole
document, then the reading of that one file ([`reading.rs`](src/reading.rs)), which the page asks for and keeps
([Reading the file shown alone](../viewer-ui/README.md#reading-the-file-shown-alone)). Entering a subcircuit another
file defines reads that file in the context of the same entry; **Edit > Check All Files** reads the others, for the
problems of every file. The readings are kept in memory for the window alone, by the same rules as on the web, and
nothing of them is written to disk: **File > Memory Cache…** turns keeping them on and off, sets the limit (256 MiB by
default, 0 keeps none), turns preloading on and off (while idle, the files of the subcircuits below the file shown
are read into the room that is free), tells how many readings it holds and their hits and misses, and clears it. The app keeps nothing of a reading but the
drawings of the objects the reading shown lists without a position, for the Not drawn pane. Explicit Solve operations
read the whole document, run the solver and are not kept.

The menus and their keys come from the page's command table ([`commands.json`](../viewer-ui/README.md#the-command-table)). On Windows the page handles the shortcut keys and the menu only shows them, because the keys reach the WebView first; on macOS and Linux the menu handles them.

The app embeds the page in [`apps/viewer-ui`](../viewer-ui/README.md) when it is built, with the drawing's web fonts in its `fonts/` when `python scripts/fonts.py web` has written them ([Fonts](../viewer-ui/README.md#fonts)); they add 17.3 MB. Without them the drawing falls back on the fonts installed on the computer. The About box gives the fonts' copyright and licence.

On Linux the build needs the WebKitGTK development packages that Tauri lists, for example `libwebkit2gtk-4.1-dev`, `libgtk-3-dev` and `librsvg2-dev` on Debian and Ubuntu. Windows needs the WebView2 runtime, which Windows 10 and 11 normally have.

## Building

The app is a single executable with the page and its fonts embedded, `rnl-viewer.exe` on Windows; write the fonts first. From the repository root:

```bash
python scripts/fonts.py web
cargo build --release --manifest-path apps/desktop/Cargo.toml
```

`apps/desktop/target/release/rnl-viewer.exe` needs no other file of the build but the WebView2 loader. Rust's MSVC toolchain, which GitHub's Windows runners have, links the loader into the executable, so that it runs as a single file. The GNU toolchain (`x86_64-pc-windows-gnu`), on a computer without Visual Studio, makes it import `WebView2Loader.dll`, which the build puts next to it and which must stay there. Either way the app needs the WebView2 runtime.

The installers come from the Tauri command line, which [`package.json`](package.json) pins at 2.12.1, with the sums of its files in `package-lock.json`. In this directory:

```bash
npm ci
npx tauri build
```

It builds the executable as above, with Tauri's `custom-protocol` feature as for production, and then the installers that the bundle settings of `tauri.conf.json` ask for, in `target/release/bundle/`; the first time, it downloads NSIS and WiX into `%LOCALAPPDATA%\tauri`. `npx tauri build --no-bundle` builds only the executable, and `--bundles nsis` or `--bundles msi` one of the installers.

On Linux, Tauri also reads [`tauri.linux.conf.json`](tauri.linux.conf.json), which selects AppImage and deb without changing the Windows settings. `npx tauri build --bundles appimage,deb` writes both to `target/release/bundle/`. The release workflow installs the build libraries, `patchelf` and FUSE support on Ubuntu 22.04, writes the same pinned fonts as Windows, and uses the pinned Tauri CLI.

- `nsis/RNL Viewer_VERSION_x64-setup.exe`, about 20 MB, installs for the current user without administrator rights, into `%LOCALAPPDATA%\RNL Viewer`, in English or Simplified Chinese as Windows is set. It adds shortcuts in the Start menu and on the desktop, and an entry among the installed apps, which uninstalls it. Tauri's uninstaller would keep in the registry where the app was installed, unless its *Delete the application data* box is checked, which a silent uninstall cannot do; [`nsis-hooks.nsh`](nsis-hooks.nsh) removes that too, except when an update runs the uninstaller.
- `msi/RNL Viewer_VERSION_x64_en-US.msi`, about 22 MB, installs for all users of the computer, into Program Files, and needs administrator rights. It is in English only, as one MSI is built per language. Its upgrade code is fixed in `tauri.conf.json`, so that a later version replaces this one even if the product is renamed.

Both show the licence in [`LICENSE.txt`](LICENSE.txt) and install it in the application folder: the MIT License, and the copyright notice and the SIL Open Font License 1.1 of the fonts the app embeds ([Fonts](../viewer-ui/README.md#fonts)). It is written in ASCII, a line per paragraph for the installers' windows to wrap, since the MSI's licence dialog reads it as Windows-1252. When the WebView2 runtime is missing, both download Microsoft's bootstrapper, which installs it: Windows 10 and 11 normally have the runtime, and embedding the bootstrapper instead would add 1.8 MB to every installer to save a download, while the bootstrapper downloads the runtime anyway. The installers and the executable are not signed, so Windows SmartScreen may warn before they run. Build the Windows installers with the MSVC toolchain so `bin/rnl-viewer.exe` has its loader linked in.

## Serve mode

`rnl-viewer --serve [OPTIONS] [FILE]...` serves the web viewer on the loopback address, as the local viewer ([`apps/local`](../local/README.md)) does, with the same server ([`crates/rnl-viewer-serve`](../../crates/rnl-viewer-serve)) and the same security: a one-time address, a key of the session, and only the folders allowed. It makes no window and no WebView: `main()` takes `--serve`, first on the command line, before Tauri starts (`src/serve.rs`).

Use the entry for your installation to start a Viewer for an agent's browser panel.

| Installation | Command |
| --- | --- |
| Windows NSIS or MSI | `rnl-viewer --serve --no-browser --reload-on-change "C:\work\top.sp"` |
| macOS from the DMG | `"/Applications/RNL Viewer.app/Contents/MacOS/rnl-viewer" --serve --no-browser --reload-on-change /absolute/path/top.sp` |
| Debian package | `rnl-viewer --serve --no-browser --reload-on-change /absolute/path/top.sp` |
| Linux AppImage | `./RNL-Viewer-VERSION-linux-x86_64.AppImage --serve --no-browser --reload-on-change /absolute/path/top.sp` |

The Windows installers place the executable in `bin` under the installation folder and add that directory to the current user's PATH. The MSI's **PATH Environment Variable** feature can be turned off in Custom Setup. Uninstall removes the entry. Open a fresh terminal or restart the agent app to pick up the new PATH. For a portable Windows copy or a Mac app dragged to another folder, use the actual executable's full path. On Linux, the desktop executable still needs its system libraries, including WebKitGTK. Use the standalone local Viewer package on an older system or headless Linux server without those libraries.

- **`--no-browser`**: the first line printed is the address, which works once. An agent shows it in its browser panel. Nothing stops the program then but Ctrl-C, or the end of its process.
- **Without it**: the system's default browser opens the page, and the program stops once the page has said nothing for three minutes.
- **The other options** include `--port N`, `--reload-on-change`, `--minimal`, `--allow`, `--site` and `--settings`. When `--port` is omitted or `0`, automatic loopback port allocation skips browser-restricted ports (Fetch §2.9 bad-port list, making at most 16 attempts while keeping rejected listeners bound, and failing with an error asking for `--port N` if none is found); an explicit nonzero `--port N` binds that exact port once without silently replacing it. Run `--serve --help` for the full list.
- **`--agent-control`** enables [shell control](#agent-control-in-the-desktop-window) for the served page.
- **What it shares with the window**: it keeps the window's settings (`settings.json` in the app's configuration folder, kept per key, so that both can be open), and finds the public packages where the window finds them.
- **On Windows**: the app is a program of the GUI subsystem. Output to a pipe or a file that started it, an agent's, is written as it is. Started from a console's shell, it writes to that console: the shell does not wait for it, so the prompt and its lines may mix, and its process number is printed.

The page is the web viewer's, built with `node apps/web/build.mjs --no-solver` into `apps/web/dist` before the app is built, which embeds it (`RNL_SITE_DIR` names another folder). An app built without it says so when `--serve` is asked for, or serves `--site DIR`. The page's fonts are not embedded twice: the site leaves out those of `apps/viewer-ui/fonts`, and serve mode gives the copy the window embeds (the feature `page-fonts-from-program` of rnl-viewer-serve). The page adds about 10 MB to the executable, 6.3 MB of it the core as WebAssembly.

## Agent control in the desktop window

A normal desktop launch opens no agent control port. Each window has its own bridge.
Choose whether to start a new window or connect to the one already showing the design.

### Start a window with control enabled

Viewer 0.7.1 supports `rnl-viewer --agent-control [FILE]`. Add `--minimal` to start
with just the drawing and floating controls. The program listens on an available
loopback port and prints a private line to stdout at startup.

```text
control: http://127.0.0.1:<PORT>/control token=<TOKEN>
```

For a served page, start `rnl-viewer --serve --no-browser --agent-control FILE`
and open the one-time page address first. Use the separate control URL for commands.

### Connect to an open desktop window

**Viewer 0.7.1 requires control at launch.** To connect to an already open window,
build from `main` or use the next Viewer release. **File › Connect Agent…** is
exclusive to the native desktop window. Web, Local, serve mode, VS Code, embeds
and sidebar panels do not offer it.

1. Choose **File › Connect Agent…**. If the bridge is off, click **Start Bridge**
   to listen on a temporary port on `127.0.0.1`. With `--agent-control`, the
   bridge is already running and the status bar shows it at startup.
2. Use **Show** and **Hide** to reveal or mask the access key. **Copy CLI Command**
   copies a state query. **Copy Agent Prompt** copies connection details and
   examples. Both include the key, even when masked. Share them only through a
   trusted private channel.
3. Close the dialog to let the agent run interactive commands. The bridge stays
   on. Both launch paths show a green dot on the `Agent: <PORT>` button at the
   lower right of the status bar. Click it to reopen the dialog. In minimal
   mode, press **M** to return to the full view.

**Rotate Key** replaces the 256-bit key and clears cached answers atomically.
The port stays the same. New requests with the old key immediately receive HTTP 403.
**Stop Bridge** stops listening and releases the port. Closing the window also
releases it. The Viewer saves neither the bridge state nor the key in
`settings.json` or `localStorage`.

### Collect a live review

These examples use the Viewer and [session helper](../../skills/rnl/references/tools.md#save-a-viewer-session)
from `main`, after Viewer 0.7.1. Run the helper from the repository root.
Set `SESSION` to a private file path. For an existing **Connect Agent…**
bridge, put the key in `RNL_CONTROL_TOKEN` or name its environment variable
with `--token-env VAR`. Keep the key off the command line.

```sh
node skills/rnl/scripts/panel.mjs session save --session-file "$SESSION" --url "$CONTROL_URL" --check
node skills/rnl/scripts/panel.mjs review --session-file "$SESSION" --json-out review.json
```

For a served page, start
`rnl-viewer --serve --agent-control --session-file "$SESSION" amp.sp`
instead of running `session save`. This [Local option](../local/README.md#shell-control)
writes the control credential privately and suppresses the control line.
For the native window, remove the helper's session file when finished.

Desktop uses native `comment_summary` IPC for the same
[`list-comments` options](../viewer-ui/README.md#the-agent-api) as Web, Local
and Panel. The helper collects the displayed level with marks and object
context, including edits visible in the current reading. After saving changes
on disk, `node skills/rnl/scripts/panel.mjs sync --session-file "$SESSION"`
requests a reload and checks that a circuit is active with no open dialog.

### Send commands

Set `CONTROL_URL` to the full URL ending in `/control`. Supply the key in the
client's `RNL_VIEWER_CONTROL` environment variable. The client also accepts
`--token TOKEN`, which can expose the key in process arguments or shell history.

```sh
rnl-viewer --control "$CONTROL_URL" --list
rnl-viewer --control "$CONTROL_URL" --state
```

Run an enabled command by its returned ID with the arguments it advertises,
using `rnl-viewer --control URL COMMAND [--arg KEY=VALUE]... [--json KEY=JSON]...`.
While **Connect Agent** is open, interactive commands return `reason: "busy"`.
The state, command list and authenticated health check remain available.
If a command returns `waiting: true`,
let the person answer the dialog and check `--state` after it closes.

The window displays each command it runs for three seconds. File and folder arguments are scoped to
the files the user opens and their surrounding project folders, folders the user chooses, and the
Viewer's configured PATH folders. Hidden paths and paths that resolve outside those roots are
refused. An agent-supplied path grants no further access.
See [Operating the Viewer for the user](../../skills/rnl/references/tools.md#operating-the-viewer-for-the-user)
for the workflow and [the agent API](../viewer-ui/README.md#the-agent-api) for the client arguments and replies.

## Installing

The installers also install and uninstall silently, for scripts and for deployment. The NSIS installer takes the directory last, after `/D=`, unquoted even with spaces:

```bat
RNL-Viewer-0.1.3-windows-x64-setup.exe /S /D=C:\Tools\RNL Viewer
"%LOCALAPPDATA%\RNL Viewer\uninstall.exe" /S
msiexec /i RNL-Viewer-0.1.3-windows-x64.msi /qn
msiexec /x RNL-Viewer-0.1.3-windows-x64.msi /qn
```

## Public packages

The public packages are the packages of the [rnl-packages](https://rich-netlist.github.io/rnl-packages/) site (extensions, symbol and style libraries, PDKs). The desktop viewer **never downloads** them, so that its functions stay offline: a build of a release that **bundles** them has the latest version of each, as they were when the release was made, and finds them without a network; they change only with a new release. The version of each is in `public-packages.json` beside them, which Help > Public Packages shows, with the licences of the site's files, `LICENSES/`.

- **Where.** A folder `public-packages`, `<name>/<version>/…` for each package and the lock file, under the Windows install folder, beside the single executable in the portable zip, among the resources in the macOS and Linux bundles, or in `/usr/share/rnl-viewer` (a Debian package) (`public_packages.rs`). The viewer writes and copies nothing: the plain single executable has no folder beside it, and so no packages. Each `<name>` directory is a directory of the search path that package lookup reads (16.2); they are searched after the user's own PATH directories, for packages only (no bare include is looked for in them), and read only.
- **In the app.** The Library has them as a read-only group of its own, *Public packages (bundled)*, after the PATH groups; Help > Public Packages says what they are, whether the build bundles them and which versions, that the other kind of download exists, where they come from, how to add a downloaded folder to the PATH by hand, and that the viewer never downloads. A missing package's hint in Problems points there. The web viewer is unchanged: its File > Include Public Package downloads on request.
- **Windows.** The NSIS installer and the MSI are one file each and carry the packages as a part the user chooses: the installer's page *Public packages* (a check box, on by default), and the MSI's feature *Public packages* in its feature tree (on by default); silently, `/PACKAGES=0` and `PUBLICPACKAGES=0` leave them out. The single executable stays the bare `RNL-Viewer-X.Y.Z-windows-x64.exe`; the one with the packages is the zip `RNL-Viewer-X.Y.Z-with-packages-windows-x64.zip`, with the same executable and the folder `public-packages/` beside it, compiled once and assembled twice.
- **Linux.** Two AppImages, `RNL-Viewer-X.Y.Z-linux-x86_64.AppImage` and `RNL-Viewer-X.Y.Z-with-packages-linux-x86_64.AppImage`, from one compile: the second is made by bundling the compiled app again (`tauri bundle`) with the packages among its resources. The Debian way of choosing at install time is a second, small package, `RNL-Viewer-X.Y.Z-linux-public-packages.deb` (`rnl-viewer-public-packages`), which puts them in `/usr/share/rnl-viewer/public-packages`, where the program of the first package looks; removing it takes them away.
- **macOS.** A disk image holds the app and is dragged into Applications, with no install step to choose in, so there are two for each architecture: `…-macos-ARCH.dmg` and `…-with-packages-macos-ARCH.dmg`, the second made by bundling the compiled app again (`tauri bundle`) with the packages among its resources, `Contents/Resources/public-packages`. Both are signed ad hoc by the bundler.
- **How it is built.** `python scripts/bundle_packages.py fetch --out DIR` writes the folder, every file checked against the catalog's SHA-256, and the lock file; `RNL_PUBLIC_PACKAGES_DIR=DIR npx tauri build --config <out>/public-packages.conf.json` gives it to the NSIS installer (the environment variable) and the MSI (the configuration, which `bundle_packages.py wix --dir DIR --out <out>` writes with the WiX fragment of the files); `bundle_packages.py zip` makes the zip of the single executable with packages. Without them a build is as it was, with no page or feature. The pages of the two installers are in a copy of Tauri's own templates, [`nsis/installer.nsi`](nsis/installer.nsi) and [`wix/main.wxs`](wix/main.wxs), of the Tauri CLI that `package.json` pins (tauri-bundler 2.10.1), with the changes marked `RNL`; look at the differences from the new version's templates when the CLI is updated. `RNL_PUBLIC_PACKAGES` names a folder of packages for a test or a build put together by hand.

## Releasing

See [the three release lines](../../docs/releases.md) for version ownership and manual `candidate_tag` mismatch rehearsals. First-release versions remain subject to the user's decision.

[`viewer-release.yml`](../../.github/workflows/viewer-release.yml) builds and releases the viewer for Windows x64, Linux x86_64, macOS Apple Silicon and Intel on GitHub's runners. To release version X.Y.Z:

1. Set the Viewer version in `apps/desktop/Cargo.toml`, `apps/desktop/tauri.conf.json`, and `apps/local/Cargo.toml`. Update both apps' Cargo lockfile entries. From the repository root, run `npm --prefix apps/vscode version X.Y.Z --no-git-tag-version` to update the VS Code extension's `package.json` and `package-lock.json` together. The web viewer reads the desktop Viewer version. The Viewer versions must agree, and the root workspace owns the independent core version.
2. Write the release's notes in `release-notes/X.Y.Z.md`, ending with the downloads ([`release-notes/TEMPLATE.md`](../../release-notes/TEMPLATE.md)). Check that `apps/local/ci/firefox.lock` names Mozilla's newest Firefox ESR.
3. Push the tag `viewer-vX.Y.Z` of the commit to GitHub.

The workflow stops when the tag is not the app's version or the notes are missing. On Windows it builds with MSVC, checks with `dumpbin` that the executable imports no `WebView2Loader.dll`, smoke-tests the executable alone in a directory, installs each installer silently, smoke-tests the installed app and uninstalls it. On Linux it builds the AppImage and deb, smoke-tests the AppImage alone in a directory under Xvfb, installs the deb, smoke-tests `/usr/bin/rnl-viewer`, uninstalls it and checks that the binary and desktop entry are gone. The tests use a D-Bus session, software rendering and isolated profiles, and keep screenshots as Actions artifacts.

The workflow builds the static local viewer for older enterprise Linux through `local-linux.yml` and tests its package with Firefox in containers of CentOS 7, Rocky 8 and Rocky 9. It also builds the universal VS Code extension through `vscode.yml`. The workflow verifies the build checksums and writes a combined `SHA256SUMS.txt`. The GitHub release *RNL Viewer X.Y.Z* contains sixteen downloads and the checksum file.

- `RNL-Viewer-X.Y.Z-windows-x64-setup.exe`
- `RNL-Viewer-X.Y.Z-windows-x64.msi`
- `RNL-Viewer-X.Y.Z-windows-x64.exe`
- `RNL-Viewer-X.Y.Z-with-packages-windows-x64.zip`
- `RNL-Viewer-X.Y.Z-linux-x86_64.AppImage`
- `RNL-Viewer-X.Y.Z-linux-x86_64.deb`
- `RNL-Viewer-X.Y.Z-with-packages-linux-x86_64.AppImage`
- `RNL-Viewer-X.Y.Z-linux-public-packages.deb`
- `RNL-Viewer-X.Y.Z-macos-arm64.dmg`
- `RNL-Viewer-X.Y.Z-with-packages-macos-arm64.dmg`
- `RNL-Viewer-X.Y.Z-macos-x86_64.dmg`
- `RNL-Viewer-X.Y.Z-with-packages-macos-x86_64.dmg`
- `rnl-viewer-local-X.Y.Z-linux-x86_64.tar.gz`
- `rnl-viewer-local-X.Y.Z-linux-x86_64-with-packages.tar.gz`
- `rnl-viewer-local-X.Y.Z-linux-x86_64-with-firefox.tar.gz`
- `RNL-Viewer-X.Y.Z-vscode.vsix`
- `SHA256SUMS.txt`

The release uses `--latest=false` because the repository's latest belongs to the core (`core-vX.Y.Z`). A version with a prerelease suffix, such as `0.2.0-rc.1`, creates a GitHub prerelease that Check for Updates skips. A manual run from the Actions tab builds and checks all platforms and keeps their individual artifacts and the combined artifact of sixteen downloads with their checksums. Publication requires a tag push. Before pushing a release tag, run the workflow on the intended commit, check every build job and the combined checksums, inspect the Linux screenshots, and confirm the versions and notes above. The site only links Linux files when the selected release tag contains the Linux bundle configuration, so earlier Windows-only releases keep valid download links.

## macOS downloads and installation

macOS 13 or newer is the configured minimum. Apple Silicon (`macos-arm64.dmg`) and Intel
(`macos-x86_64.dmg`) have separate native builds, exercised on macOS 15 runners of each architecture.
Download from the [tools page](https://rich-netlist.github.io/rnl/en/tools.html#desktop) or a
`viewer-v` release. Older release tags do not offer Mac packages.

Open the DMG for your chip, drag **RNL Viewer** into **Applications**, then eject it.
These packages carry an ad-hoc signature (`codesign` identity `-`), without an Apple Developer ID
or notarization. If macOS blocks a trusted download, use **System Settings > Privacy & Security >
Open Anyway**, or run the following and open the app again:

```sh
xattr -dr com.apple.quarantine "/Applications/RNL Viewer.app"
```

CI copies the app from the actual DMG, verifies its ad-hoc signature and architecture, sets and
removes a quarantine attribute with that command, then launches it through LaunchServices.
This proves the terminal workaround for the tested package; it does not prove notarization or
exercise the interactive Gatekeeper approval UI.

Use Finder's **Open With > RNL Viewer** for `.sp`, `.scs` and the other supported extensions;
**Get Info > Open with > Change All** sets a default if desired. Cold and already-running Finder
open events are supported. Drops use the existing native Tauri file-drop handler and keep absolute
paths for includes. Most menu shortcuts use **Cmd** (Open, Save, sidebar, Apply); **Control+Q**
uses the physical Control key for Edit Text, while **Cmd+Q** quits with unsaved-edit confirmation.
About and Quit live in the application menu. Help > Check for Updates uses the same explicit
GitHub release check as the other desktop platforms. System dark mode changes the UI; the drawing
background remains separately configurable.

Settings live at `~/Library/Application Support/io.github.rich-netlist.viewer/settings.json`.
To uninstall, quit and move `/Applications/RNL Viewer.app` to Trash. Delete the settings directory
only if you also want to remove preferences. Verify the downloaded DMG with `shasum -a 256`
and the release's combined `SHA256SUMS.txt`.

The macOS smoke uses WindowServer screenshots and Vision OCR of schematic labels in the drawing
region, with pixel density checks that reject blank/solid screenshots. It retains cold/warm file
opens, About, native Cmd/Control shortcuts, settings, and light/dark screenshots as Actions artifacts.
It does not inject a test API into the released WebView. The minimum OS is not a claim that every
older macOS 13/14 point release was exercised: native CI runs on macOS 15.

The native drop bridge is covered in Chromium/WebKit, including Unicode paths and unsaved-edit
confirmation. The CI smoke uses menus, keys and LaunchServices; a physical drag from Finder is
not automated and remains a manual Mac acceptance check. To repeat native observations of a
retained Apple Silicon release DMG without rebuilding, dispatch Desktop viewer on the branch with
`macos_smoke_run_id` set to its Viewer release run ID. The evidence records that binary's source
commit. This diagnostic cannot publish a release or refresh Pages.

## Checking for updates

**Help › Check for Updates**, which only the desktop offers, looks for a newer release when it is chosen, never by itself. The page ([`updates.js`](../viewer-ui/updates.js)) asks GitHub's API for the repository's 30 newest releases, `https://api.github.com/repos/rich-netlist/rnl/releases?per_page=30`. Of those tagged `viewer-v` and a version, neither drafts nor prereleases, it takes the one with the highest version and compares it with the app's by Semantic Versioning. A newer one is offered with a button that opens its release page in the default browser; otherwise the dialog says that this is the latest version, or why the latest could not be looked up, with a link to the releases. GitHub answers 60 requests an hour from one address without an account.

The app's content security policy (`tauri.conf.json`) lets the page reach `https://api.github.com`, and no other address outside the app; its capability (`capabilities/default.json`) lets the page open the repository's pages, `https://github.com/rich-netlist/rnl/*`, and the exact public package page, `https://rich-netlist.github.io/rnl/en/packages.html`, through Tauri's opener plugin; the app's version comes from Tauri, which has it from `tauri.conf.json`. The desktop shell gives the page the version and opens the pages ([The shell](../viewer-ui/README.md#the-shell)).

## Testing

`cargo test --manifest-path apps/desktop/Cargo.toml` tests the menu plan the page sends, read as the app draws it, the languages of the interface, the settings the page gives, read as `--solver-options` reads them, the defaults the dialog shows, taken from the solver, and the name a solved copy is offered under, and the configuration: that the app has one version, that `LICENSE.txt` has both licences word for word, that the page may reach GitHub's API but open only the repository's pages, and that the DevTools switch is not taken for the file. The files module (`src/files.rs`) is tested for the edits built over a directory of files, the include and the netlist itself, and the disk left as it was; for the encoding a file is written in (UTF-8, with its byte order mark if it has one, Latin-1 where it is not UTF-8); and for writing only the files given, where the Document names them. The core thread (`src/core_thread.rs`) is tested for the drawings of a build asked for from another thread, refused when the names are not the build's, and for a job that panics, which is an error while the thread goes on. On Windows a smoke test builds the app, starts it on a netlist of the corpus and drives its page through the DevTools port that `--remote-debugging-port` opens: the drawing is shown, the window is named after the file, a click selects an instance, Enter opens its subcircuit and Backspace comes back, and the native menu has the table's items, those of its submenus too, runs them, also from a submenu, and follows the page's check marks. Help › Check for Updates, chosen in the native menu, offers a newer release, which the test makes GitHub's API list by answering the page's request itself. Solve › Solve draws the netlist solved as a preview, with its report, and the file on disk is byte for byte as it was; Close Preview reads it again. Solve › Settings shows the solver's defaults, which the app gives, and the dialog shows the solver's refusal of a horizontal spacing of 21. What a solve gives, a copy saved and refused over a file that was read, and a solve cancelled or cut by the time limit are tested in `rnl-cli` ([`tests/preview.rs`](../../crates/rnl-cli/tests/preview.rs)), and the Solve menu of the page with a fake shell ([`tests/viewer/specs/solve.spec.js`](../../tests/viewer/specs/solve.spec.js)). The app gives the port to WebView2 itself, as WebView2 ignores `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` where the app runs elevated, as on GitHub's runners. The test needs Node 22 or later and nothing else:

```bash
node apps/desktop/tests/smoke.mjs [--port PORT] [--no-build | --exe PATH]
```

The app runs with a WebView2 profile of its own in a temporary directory, so the layout kept in your profile is left as it was, and is stopped by its process ID. The test fails at once when the app ends early, and a step fails when the page stops answering; when the WebView's DevTools port does not answer, it says what there is of the WebView: its processes, with their arguments, and its profile. `--exe` starts the app at PATH instead of building one, such as `target/release/rnl-viewer.exe` or an installed app. The page itself is tested in three browsers against a fake shell in [`tests/viewer`](../../tests/viewer/README.md).

On Linux, install `webkit2gtk-driver`, `xvfb`, `xdotool`, `dbus-x11` and `imagemagick`, build the app, and run:

```bash
dbus-run-session -- xvfb-run -a node apps/desktop/tests/linux-smoke.mjs --exe apps/desktop/target/debug/rnl-viewer
```

Both native smoke tests require painted tab labels, source text and schematic pixels, after the
startup/loading overlays clear. The Linux test checks both a WebKit snapshot and the real X11
framebuffer cropped to the WebView, saving the initial and accepted frames plus pixel evidence.
The grid, borders and a flat background cannot satisfy the checks.

For a release investigation, manually run `desktop.yml` with `linux_diagnostics=true`.
This skips the regular desktop test matrix and runs only diagnostics: released 0.1.2/0.1.3/0.1.4
AppImages, plus a CI-built release executable, AppImage and installed deb from the same commit.
Each gets 1/3/10-second X11 and WebKit captures, DOM/computed styles and rAF counts under default,
compositing-disabled, DMABUF-disabled and software-rendering environments. Separate X11-only and
ordinary native launches control for WebDriver/snapshot effects. Capture failures are retained
instead of preventing the other observations. `diagnostic_binary_run_id` reuses the exact binaries
from an earlier diagnostic run, including their source commit, and skips the historical matrix.
The diagnostic jobs only upload artifacts; they cannot publish. They also compare the original
DOM-only smoke test at the investigation's starting commit with the painted-content gate.

This test uses WebKitGTK's native WebDriver directly, with the same capabilities and automation environment as Tauri's driver. It opens a temporary copy of `04-hierarchy.sp` and its include, checks the visible window's title, the rendered SVG, the loaded `amp` subcircuit and the absence of document errors, and checks the netlist was not written. It builds nothing and also accepts a release AppImage or an installed binary. Set `SMOKE_OUTPUT_DIR` to keep screenshots. CI runs it against the debug app in `desktop.yml` and both packaged forms in `viewer-release.yml`.

The installers' test installs an installer silently, checks its files, its shortcuts and its entry among the installed apps, smoke-tests the installed app, uninstalls it silently and checks that nothing of it is left:

```bash
node apps/desktop/tests/installers.mjs --nsis SETUP [--dir DIR] [--no-smoke]
node apps/desktop/tests/installers.mjs --msi PACKAGE [--no-smoke]
```

The NSIS installer installs for you, into DIR or else a temporary directory, which the test gives in its long form: the uninstaller removes a shortcut only when its target, which Windows keeps long, reads as the installation directory was given, so an installation into a short path such as `C:\Users\RUNNER~1\...` leaves its shortcuts behind. The test stops when RNL Viewer is installed for you already, to leave it be. The MSI installs for the computer and needs administrator rights, which GitHub's runners have; the release workflow tests both.

The app runs on the WebView2 Runtime, which Windows 10 and 11 come with and the installers install where it is missing. `node apps/desktop/tests/webview2.mjs` prints its version, and with `--install` installs it first with Microsoft's bootstrapper when there is none, as the workflows do on GitHub's Windows Server runners.

## Structure

| Path | Content |
| --- | --- |
| `src/main.rs` | The Tauri application, and the commands to open a file, ask for a file and read the file named on the command line. Opening a file builds its Document with [`rnl-view`](../../crates/rnl-view/README.md) from the files on disk: one SVG per level with what on it can be clicked, the source files with the places of their records, the instances and nets of every level with the places that name them, and the diagnostics. The Document leaves out the drawings of the objects that have no position, which the Not drawn list asks for (`unplaced_drawings`) as it adds rows. |
| `src/core_thread.rs` | The thread that builds the documents, and keeps the drawings of the objects that the last build listed without a position: they hold what the model does, which is not `Send`, so a build and a request for drawings both run there, one after the other. |
| `src/serve.rs` | Serve mode, `rnl-viewer --serve`: the web viewer for a browser, with no window ([Serve mode](#serve-mode)). |
| `src/menu.rs` | The menu bar, drawn as the page plans it and translates it (`set_menu`, apps/viewer-ui/native-menu.js), with the commands that set its check marks and enabled state (which the page sends one after another, the last state of each item only, as invokes may arrive in another order: apps/viewer-ui/in-order.js), and the texts of the file dialogs the page gives with it; the languages of the interface and their catalogs, which the page asks for (`ui_languages`, `ui_catalog`). |
| `build.rs` | Besides Tauri's build, the languages of the interface: the one table of them, [`i18n/viewer-languages.json`](../../i18n/viewer-languages.json), as the web viewer has it, built into the app with their catalogs, `i18n/<lang>/viewer.json` (decision 0015). |
| `src/files.rs` | The edits built over the files on disk, and writing the files the user saved: each in its encoding. |
| `src/units.rs` | A library read in place: what a reading, a solve or an image of one of its units takes (its bindings, leaves and the library's folders, searched before PATH), a manifest told by its content among the files opened, and the folder chosen for File › Open Library Folder (both as the local program tells them: `rnl_viewer_files::library`). |
| [`../viewer-ui/`](../viewer-ui/README.md) | The page, which the web viewer shares: plain HTML, CSS and ES modules with no build step. It reaches the app only through its desktop shell, `shells/desktop.js`. |
| `tests/smoke.mjs` | The smoke test, for Windows. |
| `tests/linux-smoke.mjs` | The Linux smoke test, for the debug app, AppImage and installed deb. |
| `tests/installers.mjs` | The installers' test, for Windows. |
| `tests/webview2.mjs` | The WebView2 Runtime's version, and its installation where it is missing. |
| `tauri.conf.json`, `capabilities/` | The window, where the page is, the content security policy, what the page may call, and the installers' settings. |
| `package.json`, `package-lock.json` | The Tauri command line, pinned, which builds the installers. |
| `LICENSE.txt` | The licence that the installers show and install. |
| `nsis-hooks.nsh` | What the NSIS installer does besides Tauri's: its uninstaller leaves nothing in the registry. |
| `release-notes/` | The notes of each release, by version, which the release workflow publishes. |
| `icons/` | The application icon. |

This directory is a Cargo workspace of its own, so the WebView dependencies stay out of the library crates' builds; [`desktop.yml`](../../.github/workflows/desktop.yml) builds it on Linux, Windows and macOS, and [`viewer-release.yml`](../../.github/workflows/viewer-release.yml) releases it for Windows, Linux and macOS.

The viewer calls the shared Rust core natively, through `rnl-view`, as [decision 0008](../../docs/decisions/0008-shared-core-per-platform-frontends.md) decides; the [web viewer](../web/README.md) calls the same core through WebAssembly and shares the page in [`apps/viewer-ui`](../viewer-ui/README.md).

A missing named USE-PACKAGE keeps the core error and adds a hint to include its file in Library or a PATH directory, with a Packages-page link that opens in the system browser. Public extensions such as `analog-canvas-extensions` are not built in.

### New windows and navigation keys

E/Enter opens a selected subcircuit; Ctrl+E/Backspace goes up. Shift modifies every circuit navigation to open its target in a new viewer; Shift+E/Shift+Enter explicitly opens the selected subcircuit in a new viewer. File › New Window copies the current level, selection, saved settings and Library. Library file clicks keep the Library visible. Ctrl+Q toggles editing using physical Control on macOS too; exiting applies, Ctrl+Enter applies and exits, and Edit › Discard Changes (Ctrl+Shift+Backspace) drops pending text after confirmation while keeping applied unsaved edits. See the [shared navigation/session contract](../viewer-ui/README.md#navigation-and-new-windows).

New windows are independent processes started with `--session FILE`; the one-use JSON is removed after reading. The child is offset 24 logical pixels and reads disk files. Applied unsaved edits require confirmation before a child opens. Settings writes lock, re-read and change only the requested key.


File > Use Standard Package and the Netlist checkbox enable implicit `rnl-std-all` when reading and solving, on by default and persisted independently of Auto Include (unlike the CLI, which requires `--include-std`). Explicit headers, opt-outs and top-level includes take precedence; reading and previewing leave files untouched, and saving the entry or a solved copy that writes the entry records `@USE-PACKAGE(name="rnl-std-all", version="0.4")` only when supplied implicitly (saving a child file alone leaves the entry untouched). File > Reload Library rereads every session Library file and package, rescans PATH, and rebuilds the subcircuit index. PATH lists recognized netlists (`.sp`, `.spi`, `.spice`, `.cir`, `.ckt`, `.net`, `.netlist`, `.inc`, `.lib`, `.scs`) alongside `.rnl` packages, directly and in numeric version directories. File > Auto Include and the Netlist checkbox enable indexed lookup of undefined subcircuits; unique matches produce warnings in Problems. The switch is saved, defaults on, and also applies to Solve. Conflicting definitions require an explicit include. No include statements are written to source files by this option.
Optional public packages are maintained in [rnl-packages](https://github.com/rich-netlist/rnl-packages): installers and the `-with-packages` / `linux-public-packages.deb` downloads bundle a pinned offline copy as described under [Public packages](#public-packages), while the bare single-file binaries omit them and require adding downloaded files to Library or PATH. The missing `analog-canvas-extensions` hint remains unchanged; the desktop viewer has no online catalog picker.

## Chinese fonts on Linux

The shared web UI and netlist editor fall back to the bundled, pinned Noto Sans SC web fonts when
system fonts lack Chinese glyphs. Native Latin fonts and monospace metrics remain in use; no new
font files are shipped, and the schematic renderer and its output are unchanged. The browser loads
only the existing Unicode slices needed by the visible text.

GTK native menus, native tooltips (including HTML title tooltips) and system file dialogs cannot use web fonts. On Debian/Ubuntu, install
`sudo apt install fonts-noto-cjk` and restart the application for Chinese native menus and dialogs.
The AppImage uses the host's native fonts too. The deb recommends `fonts-noto-cjk`, which apt
installs with it by default; it is not a hard dependency, so `--no-install-recommends` leaves it out.

Linux smoke tests use a Latin-only Fontconfig profile. They compare the UI/source glyph raster
with the bundled Noto glyphs, reject the missing-glyph negative control, and retain Chinese
before/after screenshots alongside the native-window and WebKit painted-content checks.
