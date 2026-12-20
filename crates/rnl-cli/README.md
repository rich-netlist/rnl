# rnl-cli

For RNL 0.4, write `@USE-PACKAGE(name="rnl-std-all", version="0.4")` in the file header to use the standard collection. Alternatively, `--include-std` enables it for a main file that has no reference of its own; the flag defaults to off. `solve`, `write` and `replace-records` save that reference when writing the main file, so reopening does not depend on the flag. Writing an included file does not add a private standard reference to it. An explicit version or inline replacement always takes precedence. `--no-std` disables the tool setting; it does not disable explicit references.

The `rnl` command. Download a prebuilt executable from the core Release (`core-vX.Y.Z`),
or build from source. The CLI and npm package share the workspace version; Viewer and
language versions are independent. See the [download/checksum guide](../../skills/rnl/references/tools.md#the-rnl-command)
and [release procedures](../../docs/releases.md). Archives include MIT, CC0 and OFL licences.
`rnl --version` (also `-V`) prints the core version and build commit, or `unknown` when
built from a source archive without Git metadata.

```text
rnl --version                   print the core version and build commit
rnl check FILE [options]          print the diagnostics and the drawing's geometry hints; exit 1 on errors or violations
rnl render FILE -o DIR [options]  write one SVG per drawing level, or one PNG image with --png
rnl dump FILE [options]           print the effective model and diagnostics as JSON
rnl view FILE [options]           print the Document a viewer shows, as JSON
rnl explain FILE REF [options]    print the usages and groups the object REF is in, such as #M1, &vdd,
                                  #M5:d or %dp1, written as RNL refers to it
rnl groups FILE [options]         print the tree of groups of each level, with the parts each group
                                  holds directly
rnl problem FILE [options]        print what a solver reads of each level, with its hash, as JSON
rnl solve FILE -o DIR [options]   solve each drawing level and write its record of the solver back
rnl snapshot FILE [options]       print the editor interface's snapshot, as JSON
rnl catalog [options]             print the symbols, definitions and sets of the packages, as JSON
rnl strip-generated FILE -o OUT   write FILE without its type="generated" records
rnl write REQUEST.json -o OUT     write an edit transaction's ops into its netlist
rnl replace-records FILE --level TITLE --records RECORDS (-o DIR | --in-place)
                                  replace the RNL records of one level with the records in RECORDS
rnl comments FILE [options]       print the comments of each level, in threads, with what each is
                                  about and where that is drawn
rnl comment ACTION … [options]    write one change to the comments of a file: new, add, reply,
                                  resolve, reopen, edit or delete

FILE is a SPICE netlist, a Spectre netlist or a package file (.rnl), which is checked on its own;
catalog takes none. Without --dialect or --format, a netlist is SPICE or Spectre by its lines: the
first that only one of them reads decides (line 1 only when nothing else does, or when it is a
`simulator` statement); a file that no line decides is Spectre when it is .scs, else SPICE; a
`simulator lang=spectre` among the first 50 lines makes it Spectre's. A line that neither reads,
before any decides, is an error, and the file is read all the same.
A package file is one of the format rnl, told by its content: its first
record, at the start of a line, is a header record with @PACKAGE. A .rnl file is one too when its
first record starts a line or it is empty; one whose records are in comments is a netlist.
options:
  --path DIR          search packages and bare include filenames here; repeatable
  --confine DIR       read files only within the folder DIR: one outside it, as an include by an absolute
                      path, or one a link leads out to, is not found (check, dump, view and preview)
  --request           FILE is a solve request, JSON, as the WebAssembly solver takes it, and nothing is
                      read from disk: its entry, files, pool, package_dirs, search_paths, auto_include and
                      formats, read as every viewer reads them (check, dump, view and preview)
  --package-dir DIR   look for packages in DIR as well (16.2), its .rnl files; repeatable
  --no-std            do not use the standard package at the root (16.3)
  --include-std       add the standard package to a main file that has no USE-PACKAGE of it (off
                      by default)
  --std-version V     use version V of the standard package that --include-std adds; a version
                      pinned in a header record still comes first (16.3), and V not found is an
                      error only for the files that do not pin one. rnl solve does not take it
  --no-generated      read the netlist without its type="generated" records, as a solver does (2.8)
  --ignore-circuit    let a record of the solver whose circuit has changed take effect all the same,
                      with no hint; the language reading is that it takes no effect (17)
  --dialect NAME      spice, spectre, rnl or text, instead of guessing from the file
dump options:
  --file F            build only the levels written in the file F of the document, as the reading of
                      the whole document builds them; the rest is read as for the whole document
  --each-file         read each file of the document alone, as --file does, and compare it with the
                      reading of the whole document, both with what a solver reads of the levels:
                      print the differences and the times as JSON, and exit 1 on any difference
view options:
  --primitives        give each level's primitives, in scene units with y up
  --no-svg            leave out each level's SVG
  --flylines          draw the flylines (13.3, 13.7) of every net in the SVG and the primitives, to
                      check what is not wired; view, snapshot and render take it. Each is a group of
                      class "flyline" in the SVG
  --hints             give each level its geometry hints, as check prints them; experimental
  --status            give each level its solve status: fixed, unsolved, solved or stale
  --constraints       give each level its constraints after expansion, what a solver takes in, tied
                      to the Document's objects; experimental, not promised to stay as it is
  --file F            print the reading of the file F of the document alone, as a viewer that reads
                      one file at a time gets it: the Document of its levels, the subcircuits they
                      instantiate and what the reading depends on
  --bind SUBCKT       show the parameters of the subcircuit SUBCKT with the values --param gives
  --param NAME=VALUE  a value for a parameter of the subcircuit --bind names, as text; repeatable.
                      Only the Document's lists of parameters change; nothing drawn does
render options:
  --png               write a PNG image of each level instead of its SVG, drawn by the command
                      itself with the fonts it holds, so that it needs no font of the computer:
                      Latin, Greek, the signs of schematics, CJK punctuation and the 3755 common
                      hanzi of GB 2312; a character they do not map is drawn as an empty box, with
                      a warning that names it
  --font FILE         with --png, draw the characters the fonts held do not map in the font of
                      FILE (OpenType, TrueType or a collection), so that the image is the same
                      wherever that file is; repeatable, the first that maps a character draws it
  --scale N           the pixels of the PNG image for a unit of the SVG, 2 by default; at most 16
render options for inspection (all disabled by default):
  --usages MODE       usage frames: semantic (no drawing of their own) or all
  --currents          show in/out terminal currents, including explicit subcircuit port symbols
  --usage-roles       show role labels on enabled usage frames
  --overlay-style FILE  JSON: palette, width, dashes, current_color; independent of RNL styles
problem options (the levels are read without their type="generated" records):
  --level TITLE       only the level with this title: a subcircuit name, or the file name
  --solver-options S  key=value;... over the solver's defaults, as for solve: the options the hash covers
  --previous          give each level what its type="generated" record decided, as hints
solve options (the levels are read without their type="generated" records; -o or --in-place is needed):
  -o DIR              write the files solved under DIR, named as they are relative to FILE's directory,
                      with a copy of the other files they read from there, such as includes
  --in-place          write them over the files read instead
  --level TITLE       only the level with this title
  --file F            with --level, the file F of the document that the level is written in: only
                      that file is read for the level, in the context of FILE, as a viewer that reads
                      the file shown alone reads it; what is written is the same, and the preview is
                      the Document of that file (solve and preview take it)
  --solver-options S  key=value;... over the solver's defaults, for tolerance, grid, objectives,
                      budget and time_limit, as rnl-solver's canonical text writes them; the hash
                      covers them. time_limit is the seconds the resolution of a level may spend on
                      checking (8.5), 5 by default, or none for no limit: a fact whose check does not
                      finish within it is discarded with a warning, and the result may then differ
                      from one run to the next; when the conflict groups of a fact are not all found
                      within it, its hint says that the list is not complete
  --report            print what became of every fact, not only of the facts discarded, and the hints
                      of the facts of priority low and of the statements only they lose (8.5), whose
                      minimal conflict groups the solver then seeks all, not only the first
  a fact that has no solution on its own contradicts itself and fails (8.5): solve prints an error line
  for it, and solves the level and writes it back without it
  so does an absolute coordinate that would put the drawing past this implementation's limit of
  1,000,000 units from 0 (1.6)
  solve exits with 1 when an error was reported, once the files are written: one of the netlist as a
  solver reads it, whose number it gives on the standard error as rnl check --no-generated counts
  them, or one of the solver
saving options (solve and strip-generated only):
  --encoding MODE     preserve (default) or utf8; UTF-8 adds a BOM only to protect leading U+FEFF
                      copied includes that are not rewritten retain their original bytes
snapshot options:
  --parts LIST        the parts to give, of drawing, host and model; host,model by default
catalog options (the packages are those of --package-dir and the bundled ones, each read as rnl
check reads a package file, with --no-std and --std-version):
  --package NAME      only the packages of this name; repeatable
  --all-versions      every version of each package, not only the newest
write:
  REQUEST.json is {"dialect", "netlist", "author", "ops"}, the ops as the editor interface
  draft writes them; --dialect (spice by default) and --author NAME give the fields it leaves out
```

`explain` prints the usages and groups that the object REF is a member of. REF is written as RNL refers to the object: `#M1`, `&vdd`, `#M5:d` or `#M5:1` for a terminal, `%dp1` or `%core` for a usage or group, or `@file:line:col` for one without a name. It is looked for in every level, or only in the level `--level TITLE` names; each level that has it is printed in turn. There is one line for each usage, which says:
- the roles the object fills, of which usage, of which definition: `in_p of usage %dp1 (definition $DIFFERENTIAL_PAIR)`, with `one of {members}` for a member of a set role and `(through terminal s)` for an instance whose terminal fills the role;
- where the statement is;
- where the usage comes from: `written`, `made by the rule at FILE:LINE` (of a package, `made by the rule of rnl-std-fill at …`), `made by the body of %vdd1`, the usage whose definition made it, or `written back by a solver`;
- when it does not take effect, its state in capitals, with the reason: `FAILED: …`, `OVERRIDDEN: …` or `DISABLED`. A usage in effect says nothing more.

The usages that contain that usage follow, indented one step for each level up the chain, each line naming the usage it is about: `%dp1 is in turn input of usage %stage1 (definition $CASCADE)`. A usage that is a member of two usages has both, at the same indent. A chain that comes back to a usage already on it stops there, with `the chain loops back to %u`. An application that failed, and so made no usage, is listed with its error.

The groups (11.5) are listed the same way, after the usages, and the first line counts them apart: `#R1 in amp: 1 usage, 2 groups`. A group's line says `member of group %stage1`, or `member (through terminal d) of group …` for a terminal written into it, and a group's own lines say `within group %core`: a reference to a set is spread in a set (5.2), so one group is within another when all its members are among the other's, and only the smallest such groups are named. A group is in effect or `DISABLED`, which PRIORITY makes it; it is never failed or overridden. A group without a name goes by where GROUP is written, `@file:line:col`.

```text
$ rnl explain groups.sp '#R1'
#R1 in groups.sp: 1 usage, 4 groups
  left of usage %dp (definition $PAIR) · groups.sp:11 · written
    %dp is in turn a member of group %blocks · groups.sp:16 · written
  member of group %stage1 · groups.sp:12 · written
    %stage1 is in turn within group %core · groups.sp:15 · written
  member of group %pair · groups.sp:14 · written
    %pair is in turn within group %stage1 · groups.sp:12 · written
      %stage1 is in turn within group %core · groups.sp:15 · written
  member of group %core · groups.sp:15 · written
  member of group @groups.sp:20:5 · groups.sp:20 · written
    @groups.sp:20:5 is in turn within group %core · groups.sp:15 · written
``` A REF that names no object is an error that lists up to five close names. `--json` prints the same as `rnl-view`'s `MemberOf` entries, each with `outer`, the usages that contain it. The lists are [`rnl-view`'s](../rnl-view/README.md#the-usages-of-an-object) `Object.usages`. On the five-transistor OTA of the site's examples:

```text
$ rnl explain site/examples/ota5t.sp '#M1'
#M1 in ota5t: 2 usages
  in_p of usage %dp1 (definition $DIFFERENTIAL_PAIR) · ota5t.sp:12 · written
  a of usage %sym12 (definition $MIRRORED) · ota5t.sp:19 · written
```

`groups` prints the tree of groups (11.5) of each drawing level, or of the one `--level TITLE` names, to see how a drawing is divided into blocks and how many parts each block holds. The tree is the one the solver lays out (`rnl-runtime`'s `group_nodes`): the level at the root, and each group under the smallest group of the tree that holds it, siblings by their first member. A line for each node, indented by its depth, says the group's name, the devices (instances and bundles) it holds directly, those in no group under it, and how many virtual parts it holds directly, usages with a symbol of their own such as ports, grounds and dots; then its number of devices, and in brackets where it comes from. The root, `(level)`, holds the parts in no group of the tree. A group the file names goes by its name, `%core`, with `written at FILE:LINE`; a group the body of a definition makes goes by the usage that applies the definition and the definition, `%amp1 · $TRANSCONDUCTOR_Z_AMPLIFIER`, with `#1`, `#2` when that usage makes several (`$TRANSCONDUCTOR_Z_AMPLIFIER in %miller` for a usage without a name), and says in brackets where the file applies the definition, `applied at amp.sp:12`: the statement of that usage or, for a usage the body of another makes, of the usage up the chain that the file writes; `made by a rule of rnl-std-fill` when a rule of a package makes the usage. A group a rule makes says `made by the rule of PACKAGE at …`. Anything else a group names, such as a net, follows as `also &a`. `--all` names each virtual part as well, one without a name by its definition with what its first role is attached to, `$GROUND(&0)`. The groups outside the tree come after it: one whose members are those of a group of the tree, which stands for it; one that `CROSSES` a group of the tree, sharing members without either holding the other, with the members they share; one with no member with a place of its own; and one PRIORITY turns off. A level of a language before 0.4 has no tree of groups, and each of its groups is listed with all its members. The command judges nothing; `check` gives the hint `RNL9406 crowded-node` where a node holds more than 20 devices directly (`rnl_runtime::group_nodes::CROWDED`; virtual parts do not count), on the level at its first line, on a group at its GROUP or, for one a definition's body makes, where the file applies the definition. `--json` prints the tree, each level with `root`, whose `groups` nest, each with `id`, `name`, `source`, `devices` and `virtual` (every virtual part, with its `label`), and `outside`, the groups outside the tree with `state` (`same`, `crosses`, `empty` or `disabled`) and `with`, the group of the tree it is the same as or crosses.

```text
$ rnl groups g.sp
g.sp · language 0.4 · 2 groups, 4 outside the tree
  (level) · #R4 #R5 #R6 · 3 devices
    %block · #R3 + 1 virtual · 1 device (written at g.sp:12)
      %again · #R1 #R2 · 2 devices (written at g.sp:14)
  outside the tree:
    %cross · CROSSES %block: they share #R3 and neither holds the other · #R3 #R4 · 2 devices (written at g.sp:11)
    %pair · the members of %again, which stands for it · #R1 #R2 · 2 devices (written at g.sp:13)
    %off · turned off by PRIORITY · #R5 #R6 · 2 devices (written at g.sp:15)
    %e · no member with a place of its own · also &a · 0 devices (written at g.sp:17)
```

`snapshot` prints the snapshot of [`rnl-view`](../rnl-view/README.md#snapshots): the host circuit and the model of each drawing level, by ids a transaction can write back. `catalog` prints the catalog of [`rnl-view`](../rnl-view/README.md#catalog): the symbols, with their pins, boxes and labels, the ordinary definitions and the sets of the bundled packages and of those in the directories `--package-dir` gives, each package file read as `rnl check PACKAGE.rnl` reads it; of each name the newest version, every version with `--all-versions`, and only the names `--package` gives, when it gives any. It is the catalog the WebAssembly core gives for a catalog request. `write` writes the ops into the netlist with [`rnl-edit`](../rnl-edit/README.md) and saves the result as OUT, reading the netlist under the name of OUT when the request names no `file`, so that a Spectre netlist saved without the `.scs` suffix gets its header where Spectre reads it (2.2); `rnl check OUT` then says how it reads.

`check` prints each diagnostic, a violation (7.6) among them, with its place and its kind, the number and the short name of the toolkit's list ([`rnl-runtime`](../rnl-runtime/README.md)), such as `error t.sp:3:5: RNL3120 param-wrong-type: …`; a geometry hint the same way, with its kind of the 7000s. `dump` gives each diagnostic's `code` and `name` too.

What the command says of its own, on the standard error, is written the same way, without a place: `error: RNL8010 cli-option-needs-value: --level needs a title`, `warning: RNL8007 cli-format-path-unused: …`, and the line `rnl solve` prints for a file with no drawing level, `hint: RNL8026 cli-solve-no-level: …`. Such an error exits with 2: an unknown command, said so with a FILE or without one, an unknown option, an option without its value or given to a command that does not take it, and an error reading or writing a file. An error that a library of the toolkit gives, such as a netlist that cannot be read or an edit that `write` cannot make, is printed as `error: …` without a kind for now. `rnl --help` prints the usage on the standard output and exits with 0.

`render` writes the first level to `STEM.svg`, `STEM` the name of `FILE` without its suffix, and each other level to `STEM.TITLE.svg`, its title with each character a file name may not hold made `_`. Two titles that come to one name, such as `A+B` and `A_B`, or to names that differ in case alone, still give two files: the later level's name gets `-K` after its title, `K` its number in the list of levels, so `STEM.A_B-2.svg`.

`render --png` writes a PNG image of each level instead of its SVG, for a reader that takes images, such as a model: the command rasterizes the SVG itself with [resvg](https://github.com/linebender/resvg), in Rust, on white, `--scale` pixels for a unit of it, 2 by default. It draws text in the faces it holds in [`fonts/`](fonts/), Noto Sans SC Regular and Bold subset to Latin, Greek, the signs of schematics, CJK punctuation and the 3755 common hanzi of GB 2312 level 1 (OFL-1.1, [decision 0009](../../docs/decisions/0009-fonts-shipped-with-the-core.md)), whatever family a drawing names and with no font of the computer, so an image is the same offline and everywhere. `--font FILE`, repeatable, gives fonts for the characters those faces do not map, such as the other hanzi, hangul or kana: the first that maps a character draws it, so the image is the same wherever those files are. A file that cannot be read, or holds no font, is an error (RNL8039), and `--font` without `--png` is one too. A character no font maps is drawn as an empty box, and a warning (RNL8040) names the first eight of them in each image, with how many more.

Without a solver, `render` draws only what has coordinates. `check` says what is missing: after the diagnostics it prints, for each drawing level, how many objects have no position and how many constraints hold, need a solver to move something, or could not be checked. `view` prints the Document of [`rnl-view`](../rnl-view/README.md), what the desktop viewer shows, for tools and for comparing builds; with `--primitives` each level has its primitives as well, with `--no-svg` no SVG, with `--status` its solve status, `solve`: `fixed`, `unsolved`, `solved` or `stale`, with `--flylines` the flylines of every net, each with a hit of kind `flyline` (off by default, as in `render` and `snapshot`), and with `--constraints` its constraints after expansion ([`rnl-view`](../rnl-view/README.md#the-constraints-of-a-level), experimental). The standard packages in [`libraries/standard`](../../libraries/standard/README.md) are built into the command through `rnl-view`; this crate adds the files and package directories on disk (`FsProvider`, from [`rnl-files`](../rnl-files/README.md)).

The commands read the language 0.4 alone (16.1): a file in the version it declares, an included file without a header record in that of the file that includes it, and a main file without one in 0.4, the tool's default, with a hint. A file of any other version is of an unsupported version: none of its RNL is interpreted, its host netlist is still read, and RNL2102 `version-unsupported` is an error at its declaration; for a file of 0.2 or 0.3 the message says that core 0.5.7 reads the file and that its `rnl upgrade` writes it in 0.4. This core has no `rnl upgrade`: the command says where to find it. The record of the solver refers to the objects without a name by number (5.9), and WIRE given a wire rewrites it, which `check`, `dump`, `view` and `render` draw and `problem` gives as rewritten ([`rnl-runtime`](../rnl-runtime/README.md#wire-given-a-wire)); the hint of a fact discarded in a conflict names every set of facts taken in that it conflicts with, by the places of their statements, each of which gets a hint that names the facts discarded because of it (8.5); the standard collection `rnl-std-all` brings in `rnl-std-spice` for the SPICE sections and `rnl-std-spectre` for the Spectre sections, through its header records with `language` (2.8, 16.3); and T, O, U and Z have terminal names by default (6.12).

`problem` prints the `LevelProblem` of each level that [`rnl-runtime`](../rnl-runtime/README.md#for-a-solver) gives a solver: the objects with their slots and references, the symbols, the geometric facts in the order of 8.5, the wires, ROUTEs, groups and usages, the nets with the pins, wires and ROUTEs on each and the nets of each virtual part and text, and the level's `sig2` hash. Its `facts` are those of `view --constraints`, by the same conversion, without their `what`. It is for looking at what a solver will get; `--no-generated` shows how the other commands see a level before it is solved. The options part of the hash is the digest of the solver's canonical text of its options, the defaults or those `--solver-options` gives over them as for `solve`, so that the hash is the one `rnl solve` writes with the same options. A text that its owner's symbol places is `{"in_symbol": 3, "local": [1, 1]}`, with `"x"` or `"y"` and its slot when a PLACE or an offset in the scene replaces the symbol's position on that axis (13.3). A reference is the text that refers to the object, such as `"#M1"` or `"%dp::mid"`; `{"generated_by": 3, "path": "::g"}` for an object reached through the usage `usages[3]` that a rule made; or `null`. An object without a name has its number instead (5.9): `{"number": 3, "path": ""}`, and `{"number": 3, "path": "::mid"}` for a local object of the usage numbered 3. One without a name in the body of the usage `usages[0]` that a rule made has the number it takes among the objects of the record that writes that usage out: `{"generated_by": 0, "number": 1, "path": ""}` is the first of the objects that the statement writing it out makes, which are numbered after the level's `authored_numbers` and the `written_numbers` of the usages written out before it.

With `--previous`, each level also has `previous`, the decisions of its record of the solver mapped onto the problem, as hints for a warm start ([`rnl-runtime`](../rnl-runtime/README.md#the-previous-result-and-the-solve-status)), or `null` when it has none: `hash` as written, `same_input` (`null` for a hash that is not `sig2`), `numbering` (`null` when the record uses no number), `placements` with the index of each object, its coordinates `x` and `y`, each `null` when the record does not give it, and its orientation, `wire_routes` with the index of each wire that the record rewrites and its points as drawn, and `wires`, the wires that the record writes itself, as for ROUTE, with their nets and points. The levels are read twice, without their records of the solver and with them, or once when the file has none; the rest of the output is as without the option.

In the solver input, a wire anchor at a pin uses `pin`, while a point at the
same coordinates uses `pin_position`: `{"object": 0, "pin_position": 1,
"reference": "#R1::p::position"}`. Both follow the symbol's position and orientation,
but only the pin anchor connects the wire to that pin. Solvers must retain the
distinction and the position reference when writing a wire back.

## preview

`preview` solves FILE as `solve` does, with its options, and writes nothing: it prints, as JSON, `{"document": …, "report": …}`, the Document of the files as solved, with its flylines, the texts of the solve held over the files, and the report of what became of each fact. The desktop viewer's Solve menu shows the same ([decision 0010](../../docs/decisions/0010-desktop-viewer-solves-as-a-preview.md)), which [`rnl_solve::preview`](../rnl-solve/src/preview.rs) gives:

- **The report, per level:** every fact in the order of 8.5, `kept`, `discarded` with the groups of facts it conflicts with, `undecided` within the time limit, or `failed`, and whatever that is, `holds`: whether the fact holds where the texts of the solve, read back with their records, draw the objects, within the tolerance of the solver (11.7), or `null` when a point it needs has no position there or one that the viewer chooses; the hints by statement; the solver's errors, warnings and notes; what the record cannot hold; and the ROUTEs left in parts.
- **Located:** each line has `at`, the index of a file of the Document and the line there, found by reading the texts solved again as a solver reads them. A fact that a rule of a package makes has none.
- **The notes:** the lines of the levels not solved.
- **Saving it:** `preview::save_copy` saves a copy of a solve, refusing any place over a file that was read. It saves one file when the solve writes one and reads no other (`preview::one_file`). Otherwise it saves a folder, as `solve -o DIR` writes it.
- **Watching it:** `solve::solve_watched` tells a watcher of each level before it is solved, and stops at its word. `preview::StoppableClock` is past the time limit once stopped, so that the level under way stops checking its facts.
- **Following it:** `progress::solve_progress` and `preview::preview_progress` give every step of the solve as an event: each level with its limit, the stages, the work, each better candidate, and each level's end. `rnl solve --progress=json` writes the same events, one JSON object per line, on the standard error. See [solver progress events](../../docs/solver-progress.md).
- **Reading once:** the preview takes the readings the solve made instead of reading the same texts again (`solve::SolveRun::readings`): the document with the records written, as the solve's check that a record reads back read it, or, on a level with dots to place, the trial of its dots that passed, when the texts it held are the files the solve wrote; and the files as they were, for the settings checked. The write-back takes the record that check finished. The preview reads the texts the solve wrote once more, as a solver reads them, for the lines of the facts; its Document takes that reading and the one with the records written (`rnl_view::build_taking`), as the tool's settings other than `junction` are not among what a reading takes (`Options::reads_as`, `ReadOptions`). What is taken is what reading again gives, so the output is the same.
- **The level's file alone:** in a document with levels in several files, the check that a record reads back and the trials of its dots read the document for the level's file alone (`Options::only_file`, `rnl_runtime::solution::level_file_scope`), as the finish of its numbers does: each level such a reading builds is the one the whole document builds, so the check decides the same, and the levels of the other files are not read. The check compares the diagnostics within the level's file: a trial adds PLACEs to the level's dots alone. A preview of the whole document needs the readings of the whole document, which it takes instead of reading again, so its solve keeps those (`SolveOptions::whole_readings`, which `preview` sets); a preview of one file, as a viewer that reads the file shown alone makes it, reads that file alone throughout. A preview takes a reading of the solve only when it was read as the preview reads, of the whole document or of the file shown, so a reading of a level's file never stands for the whole document's. The running numbers of a reading, the ids of the objects without a name and of the symbols' views, count what it built: those of a reading of one file differ from those of the whole document's, so the readings of one check are all of one kind and none is matched against the other. With `SolveOptions::check_whole`, as the tests set it, each reading of the level's file is made of the whole document as well, its part of the level asserted the same, the running numbers left out, and each trial checked on both, its verdict asserted the same.
- **Counting once:** a reading with the records of the solver first reads the document without them, to count the objects of the authored records (5.9). The check that a record reads back, and each trial of its dots, finish a record that uses a number on the document with it written, without its `numbering` (`rnl_view::RecordFinisher::finish_written`), and that count is taken by the reading of the document with it written with its `numbering`, and by the finish of the next trial, when the two texts of the level's file have the same lines but those of the record, which is a record of the solver over as many lines in both. The reading without the records of the solver does not read that record, so it counts the same. A record that uses no number is finished as before, without reading the document. Each reading of the solve gives its count, and the finish of a record and the reading of a record written take the count of the reading that the level's problem was read from, when the record written moved no other record (`rnl_runtime::interpret_taking`). The preview reads the texts written without the records of the solver before it reads them with them, and the second takes the first's count.
- **One file:** with `--level` and `--file F` (`SolveOptions::file`), only the file F that the level is written in is read, in the context of FILE (`rnl_runtime::Options::only_file`), as a viewer that reads the file shown alone reads it. The level read so is the one the whole document has (`rnl_runtime::per_file`), so the solve, the record and what is written are the same as without `--file`. The Document is then the reading of that file alone, as `view --file` prints it of the texts solved (`rnl_view::build_file`): its levels numbered as the whole document numbers them, the texts of the other files left out, with `file`, `children` and `inputs` beside it (`preview::Preview::shown`), and the report locates its lines in that Document. A solve request takes it as `file`.
- **Spacing it again:** `respace::respace` and `preview::respace` start each level from where its record of the solver puts the objects, route the wires again and widen the gaps to the settings' spacing, nothing searched; a level whose record does not fit the netlist as it is now is left as it is, with the reason. See [respacing a solved drawing](../../docs/solver-respace.md).

## solve

`solve` reads FILE as a solver reads it, without the records with `type="generated"` in any of its files (2.8), solves each drawing level with [`rnl-solver`](../rnl-solver/README.md), or only the level `--level` names, and writes the level's record of the solver at the end of its text in place of its old ones (14.8, 17): `@RNL(type="generated", priority="high", author="rnl-solver 0.1", hash="sig2:...", circuit="...") {...}`, with the check of the circuit of the level as it was solved (`circuit`, 17), the positions (those the file fixes too, but where a text follows what it is attached to, 13.3, and but what the solver leaves free: a text that no fact reaches attached to a wire, a net or anything else the solver has no point for, such as a graphic or a terminal without a pin, named or not, which the viewer places next to what it is attached to, 13.3, and a supply, ground or port symbol without a name that no fact reaches, on a net that no ROUTE or wire written draws, which the viewer leaves unplaced, 11.1), the orientations, the wires routed for ROUTE and their junctions, and the check of its numbers (`numbering`) when it uses a number (5.9). A level of an included file is written into that file. The old records replaced are those that apply to the level: written in its text, and, although a solver does not write scope= (2.6), written for it with scope= in a level above, in whatever file; a record with scope= written in a level's text for a subcircuit below stays with that subcircuit. A record removed from a line whose rest holds tokens, which fail after a record (2.4), leaves `@RNL {}` before them, so that they still do and are still reported. Every file written has a header record with its version (16.1): one without gets `@RNL(type="header") { @VERSION("0.4")}`, on the line after its title, or after its first line when that is a comment of an included file, and after a comment line put first when that is a statement; a header record without VERSION gets it. The header record stays the first record of its file (2.8): one written after a subcircuit that gets its record, which would come before it, moves where a new header goes (2.2, 2.8), on line 2 after the title, or after the `simulator lang=spectre` that is the first statement of a file in `//`, and otherwise above it in `*`, with its version and the indentation of its lines; in a file read only through library sections it moves above the subcircuit instead, as line 2 is not read there. It moves before any level of its file is written, so that every record written into the file, that of the file level solved before the subcircuit too, follows the carrier it has there, `*` above the switch, and the next solve writes the same; a record replaced leaves no line that holds only its marker. Writing a level back moves the lines of the levels after it in its file, so the document is read again before the next level, with the texts written so far over the files. A record that would go into a region written to be encrypted (`.prot … .unprot`, `protect … unprotect`), where it is gone once the region is encrypted (2.2), goes before the region; a level whose own text lies in one, as a subcircuit of an encrypted library does, is solved but not written, and its report has a note that says so. In a `simulator lang=spice` section of a Spectre file, where `//` is no comment, a record is written with `*` (2.2). A tool writes only 0.4 (16.1): a file of 0.2 or 0.3 is not read, so nothing is written into it (below). `strip-generated` writes nothing into a file but removes the records of the solver; a main file of a version this core does not read is kept as it is (16.1): it reports RNL2102 at the declaration, exits with 1, and writes nothing.

A level whose file, or a file above it, declares a language version that the reading does not interpret is not solved: no RNL of that file is read, and the file is kept as it is (16.1), so nothing is written into it, and the level's line says so and why, as for a file of 0.2 or 0.3.

One of `-o DIR` and `--in-place` is needed. `-o DIR` writes each file a level was written into under DIR, by its name relative to the directory of FILE; a file outside that directory, such as one included from `../`, has no name there, which is an error, and nothing is written. So that the files under DIR read as the files solved do, the other files the document reads from the directory of FILE, such as an include of models or a package named by `path=` (16.2), are copied there as they are; a file it reads from outside that directory is not copied, and a warning names it. `--in-place` writes the files over themselves. A file is written in the encoding it was read in: UTF-8, with its byte order mark when it had one, or Latin-1. When a Latin-1 file would need a character Latin-1 cannot hold, nothing is written and the error names the character; `--encoding utf8` writes such files as UTF-8 instead. `strip-generated` follows the same rule ([output encoding](../../docs/output-encoding.md)).

`--solver-options` gives settings over the solver's defaults, `key=value` pairs separated by `;` as the solver's canonical text writes them, such as `grid=none;objectives=wire_over_symbol,crowding+overlaps*2;budget=astar_expansions:1000`; an unknown key, a key given twice or a value that does not read is an error. The canonical text of the options used is printed first; its digest is the second segment of the hash (17), the first being the digest of the level's input, which is what a viewer compares.

`--check` checks the solver's settings and solves nothing: no `-o` or `--in-place`, and no file is written. For each level it prints the settings in effect, one a line, each with where it comes from in the order of 14.10: the solver's `default`, a `package:NAME`, the file's `header`, the `level`'s own records, the `command-line`, with `file:line` (`at`) for one written in a package, the header or a level. Then come the warnings, for what a solve ignores and says so (a run setting in the file, an unknown key), and the errors (a value the solver does not take, in the file or on the command line, a SOLVER-CONFIG that the reading fails). Every problem is reported with its key, not only the first. Without FILE it checks the command line's settings alone. A value of the file that is not taken is an error for its key alone (14.10): the value before it stays in effect, or the default, and the error names both, so of each key the last value the solver accepts is in effect; a solve goes on with it and exits with 1. A bad `spacing_x`, `spacing_y` or `junction` is the reading's error, and the solver does not see it. `--json` prints the same as JSON, `{"ok", "levels": [{"title", "settings": {KEY: {"value", "from", "at"}}, "warnings", "errors"}]}`, an error of a value not taken with `refused`, `{"value", "from", "at"}`. It exits with 1 when a level has an error, with 0 otherwise, and with 2 when the command line itself is wrong. [`rnl_solve::solve::check_settings`](../rnl-solve/src/solve/check.rs) gives the same to a viewer; to check a viewer's own settings text, it is called without a file.

`time_limit` limits the time the resolution of each level spends on checking for a solution, as 8.5 allows: 5 seconds by default, measured on the wall clock (`solve::WallClock`), another number of seconds, or `none` for no limit. It covers the checks of the facts, each on its own first and then in the order of 8.5, and the search for all their minimal conflict groups, nothing else: the witness taken as written, the search, the coordinates and the routing are counted in work. When the groups of a fact are not all found within it, its line gives those found, each minimal, and ends with `(the list is not complete: the time limit was reached)`, as does the head of the hints by statement. A fact whose check does not finish within it is discarded undecided, and so is every later fact that needs a check, each with a warning (7.6); a later fact that the placement reached by then already satisfies is kept, and every fact kept still holds. A fact whose check on its own does not finish is undecided too, not failed. The positions are still taken from the facts kept with their constants as written, which is not timed: a `PLACE(5.5, 0)` decided before the time ran out is written as `5.5`, not a tolerance off, so that a viewer reading the record back does not drop the author's own PLACE. The result may then differ from that of 8.5, and from one run to the next; with `time_limit=none`, or whenever no check reaches the limit, it is that of 8.5, the same on every run. The limit is part of the options the hash covers, so a record solved without one has another hash than one solved with the default. `solve::solve_with_clock` takes the clock from the caller, such as a test's clock that advances by a step at each reading.

For each level, `solve` prints the facts kept and discarded in the order of 8.5 (every fact with `--report`), each discarded fact with its hint (8.5): every minimal group of facts kept before it that it conflicts with, such as `it conflicts with [2] and [4]; or with [2] and [6]`, each fact of them described once below, or, when its check did not finish within the time limit, `not decided within the time limit of the solver (8.5)`; then the hints by statement, each statement whose facts are in such a group with the facts discarded because of it, such as `T4-miller-conflicts.sp:50 [3] DISTANCE left-to-right min=2 {#M6} {#M7} took part in discarding [7]`, a statement in the body of a definition named by its usage, where the usage is written, with the roles as the level writes them, a role that cannot be referred to left out, and the line of the definition (`%dp, the usage of $MIRRORED_LAYOUT at T4-miller-conflicts.sp:29 with #M1(left) #M2(right) #M5(axis) (rnl-std-semantics.rnl:120 of its definition) ...`); for a statement in a definition used in the body of another, the line is of the innermost and every definition of the chain is named, as for a fact (`%o1, the usage of $OUTER with #R1(a) #R2(b) (p.sp:6 of $PAIR, from $OUTER in $PAIR) ...`). Discarding a fact of priority low is expected, and its hints may be left out (7.6): without `--report` its line says only that, and a statement that only such facts lose is not listed; nor does the solver seek its groups beyond the first, which its deletion filter gives (`SolverOptions::hints_for_low`), and a note says that the groups of such facts are listed only with `--report`, as enumerating them can cost far more than the rest of the resolution: as for the low DISTRIBUTE of corpus 03, whose groups are not all found within as much work again as its resolution; the solver's errors, each on a line of its own beginning with `error:`, one for each fact that has no solution on its own, which contradicts itself and fails (8.5, 7.6), such as `  error: the fact [3] ALIGN (amp.sp:12) contradicts itself and fails (8.5, 7.6)`: it takes no part in the resolution, the level is solved and written back without it, the head of the level says how many facts failed, and `--report` lists it as `failed`; the solver's warnings, each on a line of its own beginning with `warning:`, such as `  warning: the fact [12] ALIGN (amp.sp:40) was not decided within the time limit of 5 s and is discarded (8.5)`; what the record cannot hold (`unsolved`, such as the position of a text without a key that a rule makes, which the viewer places); the ROUTEs left in parts; the objectives configured but inert; the solver's notes; its work counters and the time it took; and the hash. Then it prints the files written and the files copied. A fact is shown by its rank, what it says, its priority, where it is written and the definitions it was expanded from:

```text
level T4-miller-conflicts.sp (file in T4-miller-conflicts.sp): 102 kept, 4 discarded of 106 facts
  ...
  discarded [7] ALIGN x {#M6 #M7} (normal, T4-miller-conflicts.sp:42): it conflicts with [3]
      [3] DISTANCE left-to-right min=2 {#M6} {#M7} (normal, T4-miller-conflicts.sp:50)
  discarded [23] ALIGN y {#M1 #M2} (normal, T4-miller-conflicts.sp:40): it conflicts with [0] and [4]
      [0] the y of #M1 = 0 (high, T4-miller-conflicts.sp:48)
      [4] the y of #M2 = 3 (normal, T4-miller-conflicts.sp:49)
  discarded [59] ALIGN y {#VIP #VIN} (low, T4-miller-conflicts.sp:45): of priority low, which is expected; --report lists what it conflicts with (8.5)
  discarded [72] ALIGN y {#M1 #M2 %dp} (low, rnl-std-semantics.rnl:120, from $MIRRORED_LAYOUT): of priority low, which is expected; --report lists what it conflicts with (8.5)
  statements whose facts took part in discarding (8.5):
    T4-miller-conflicts.sp:48 [0] the y of #M1 = 0 took part in discarding [23]
    T4-miller-conflicts.sp:49 [4] the y of #M2 = 3 took part in discarding [23]
    T4-miller-conflicts.sp:50 [3] DISTANCE left-to-right min=2 {#M6} {#M7} took part in discarding [7]
  ...
  work: 11349 resolve nodes, 142572 pivots, 0 candidates, 1155705 A* expansions
  time: 7.506 s
  hash: sig2:828eeb8dd99e465c.6fda231b9c0a9e7d
wrote out/T4-miller-conflicts.sp
```

It exits with 1 when an error was reported, once every file is written: an error of the netlist as a solver reads it, whose number it gives on the standard error, as `rnl check --no-generated` counts them (7.6), or an error the solver printed, a fact that contradicts itself; with 0 when there is none; and with 2 when a file cannot be read or written, having printed the files it wrote before, or when the arguments do not read. The library has the same steps for tools and tests: `solve::solve` gives the texts without writing a file, `solve::write` writes them where `solve::Target` says and gives what it wrote and copied (`solve::Writing`), `solve::lines` gives what the command prints of the levels, `solve::report` of one level solved, `solve::errors` how many errors the solver reported. The hints of the facts of priority low are in `solve::report(level, true)` when the level was solved with `SolverOptions::hints_for_low`, as `--report` solves it; without it the line of such a fact says that the solver did not seek what it conflicts with.

## replace-records

`rnl replace-records FILE --level TITLE --records RECORDS (-o DIR | --in-place)` puts the new drawing of one level back into a netlist that has RNL records already, such as an engineer's own files after a tool redrew one subcircuit, and changes nothing else. FILE is the main file of the netlist and may include others; `--level` is the title of the level as `explain` and `solve` take it, a subcircuit name or the name of a file; RECORDS is a file of RNL source without comment markers, one or more `@RNL(...) {...}`, the level's whole new drawing. The file that holds the level is written where `-o DIR` or `--in-place` says, exactly as `solve` writes its files (one of them is needed; `-o DIR` writes the file under DIR by its name relative to the directory of FILE and copies the other files the netlist reads there, `--in-place` writes it over itself), in the encoding it was read in, with `--encoding utf8` as for `solve`.

```text
$ rnl replace-records top.sp --level amp --records amp.rnl --in-place
replaced the records of amp in lib/amp.inc: 2 removed, 1 added
```

Every record of the level in its file goes, the ones an author wrote and the solver's (`type="generated"`, and one written for the level with `scope=` above it in the same file); the records given are written at the end of the level's own text, behind the comment marker the file uses for RNL (`*`, or `//` in Spectre's dialect), in the file's line endings. The header record, the comment records (`type="comment"`, 2.10), the records of every other level, every host statement and comment, and every byte of every other file stay. Nothing is merged into the records that were there, and no revision is kept. RECORDS with nothing in it only takes the old records out. It works on files of the language 0.4; a file of another version is refused, as below.

It refuses, writing nothing, printing `error: RNL8xxx short-name: the reason` on the standard error and exiting with 1, where the level cannot take the records or they do not read: no level has the title (RNL8403) or several do (RNL8404); the level has no place for a record, as its text lies in a region written to be encrypted (`.prot` ... `.unprot`, RNL8405), in a host region excluded from writing (RNL8406) or in a library section the netlist lacks (RNL8407); the records would come before the header record of their file (RNL8408); the file declares a language version that is not interpreted (RNL8409); or the records given do not read (RNL8410, RNL8411): the netlist is read again with the new text, and an error in the new lines refuses, with the line of the records given. A file or arguments that cannot be read exit with 2, as in the other commands.

## comments

`rnl comments FILE [--level TITLE] [--json]` lists the comment records (`type="comment"`, 2.10) of each level of the netlist FILE that has one, or of the level `--level` names: a line for the level, with its counts, then each thread, a comment and the replies to it indented under it. A comment's line gives its `id`, `open` or `resolved`, what it is about and where that is drawn (the level, `#R1 at (0, 0)`, or an anchor not found or without a position), who wrote it, when, its file and line, and how many marks its body has; its words follow, a line break of `text` (`\\`) a new line. A reply to an `id` the level does not have is a thread of its own, marked so; so is the first comment of a cycle of replies, which no other thread reaches, marked `reply to ID`. `--json` gives, for each level, its title and its comments as `rnl view` gives them (`Level::comments`): the anchor, what it names, the origin of the marks and the marks.

```text
$ rnl comments review.sp
review.sp · 2 comments, 1 open
  k3f9ab · resolved · #R1 at (0, 0) · reviewer · 2026-12-07T10:02Z · review.sp:4 · 1 mark
    Why 1k here?
    p2q8zz · open · agent · 2026-12-07T10:20Z · review.sp:8
      It sets the gain
```

### Read a sketch

```sh
rnl comments review.sp --summary --json
rnl comments review.sp --id k3f9ab --json
rnl render review.sp -o notes --comments
rnl render review.sp -o notes --layer blue --dark
rnl render review.sp -o notes --comment k3f9ab --crop context --png
```

Start with `--summary` to read the text, layer, bounds, counts, stroke length and spatial evidence without the point arrays. Use `--id` with the regular JSON listing for the full marks. The summary supplies a temporary `file:line:ordinal` key for a record without an id. It identifies a projection in this reading only. A comment id belongs to its source file. If several records or levels match, add `--source FILE` and `--level TITLE` or the numeric `--host N` from the summary.

`--comments` overlays numbered marks. `--layer NAME` restricts them to one layer. `--comment ID` selects one projection and implies the overlay. `--crop context` frames its ink and anchor with four scene units of context. It needs a unique id and a drawable mark or anchor. The SVG viewport clips the picture but the SVG still contains the underlying drawing. Use PNG for a raster crop. See [comment inspection](../rnl-view/README.md#comment-inspection) for units and candidate ranking.

`rnl comment` writes one change to the comments of one file, at the user's request (17), as `rnl_edit::comments` writes it:

```text
rnl comment new SOURCE --out FILE
rnl comment add --into FILE [--text TEXT] [--layer NAME] [--level TITLE] [--scope SUBCKT] [--anchor REF] [--by NAME] [--mark GRAPHIC]…
rnl comment reply ID --into FILE --text TEXT [--by NAME]
rnl comment resolve ID --into FILE
rnl comment reopen ID --into FILE
rnl comment edit ID --into FILE [--text TEXT] [--layer NAME] [--mark GRAPHIC … | --clear-marks] [--marks-at anchor|scene]
rnl comment delete ID --into FILE
```

For a sketch, repeat `--mark` with one literal graphic per stroke. A new comment needs text or at least one mark. In an edit, providing marks replaces the whole list in order. Use `--clear-marks` to remove all strokes while keeping the text. Omit both options to keep the existing marks. A layer, text and replacement strokes can change together.

`--into FILE` is needed: the file changed, written over in the encoding it was read in. It is the netlist itself, or a comment file that includes it, which `rnl comment new SOURCE --out FILE` writes: a title, the include of SOURCE by its path from the directory of FILE, and a header record, in the dialect of SOURCE or `--dialect`; FILE that is there already is not written over (RNL8042). The command knows no name for a comment file and has no default: where it is kept and what it is called is for the user or the tool that calls it. `add` writes a new comment at the end of the level `--level` names, the file level by default, with `--scope`, `--anchor`, `--by` and a mark of its body for each `--mark`, such as `--mark '@RECTANGLE {(-2, -3) (10, 6)}'`; `reply` answers the comment ID, at the end of its level; `resolve` and `reopen` set its status; `edit` gives it new words; `delete` takes it out with its thread: every comment of FILE that answers it, or answers one of those, and so on, which the command counts in what it prints. A new comment has a new `id`, which the command prints, and the time, UTC to the minute; `resolve`, `reopen` and `edit` set `modified` to it.

```text
$ rnl comment add --into review.sp --anchor '#R1' --text 'Why 1k here?' --by reviewer
added the comment k3f9ab to review.sp
$ rnl comment resolve k3f9ab --into review.sp
resolved k3f9ab in review.sp
```

It refuses, writing nothing, printing `error: RNL84xx short-name: the reason` on the standard error and exiting with 1, where no comment of FILE has the ID (RNL8412); the comment is in another file, such as the netlist a comment file includes (RNL8413); the level is in another file, where a comment file names a subcircuit of its netlist with `--scope` (RNL8414); a token that is not a string value does not fit on a line (RNL8418), where a long text is written in pieces instead; the level has no place for a record (RNL8416); or the comment does not read, such as a mark that is not a graphic (RNL8417). A comment without words or marks, or a reply without words, is RNL8604. Arguments that do not read exit with 2: an action that is not one of these or the wrong arguments for it (RNL8041), a needed option left out (RNL8036), an option of another action (RNL8011).

## Tests

The crate's integration tests run the [conformance corpus](../../tests/conformance/README.md) and the writeback round trips, check the problems given to a solver over the corpus and the [solver cases](../../tests/integration/README.md), how PRIORITY goes through nested usages and turns groups off, the records written into a subcircuit with `scope=`: the names they bind, their syntax errors and their rules, which reach the levels below it, the numbers of the objects without a name with their check, WIRE given a wire, the hints of conflicts, the terminal names of T, O, U and Z, and the constraints that have no solution on their own, write a hand-made solution back and read it again, with numbers, rewritten wires and the check, and with what the writer leaves out, give the record of the solver back as hints, by name, by number and through the usages that rules make, with the solve status of each level, a text that no fact reaches on a wire or a net leaving nothing to decide, and build the Document over the disk as the desktop viewer does: by absolute paths, with the files read by `FsProvider`.

`tests/replace_records.rs` runs `rnl replace-records` on netlists of several files: the subcircuit of an included file, in CRLF line endings, replaced with the main file and every other line of the included file byte for byte as they were, the record of the solver of that level gone and those of the other levels kept, the records read back as given, a Spectre file in Latin-1 whose bytes stay, `-o DIR`, and the refusals (a subcircuit inside `.prot` ... `.unprot`, records with an error or no record at all, an unknown level, a version that is not read, the arguments) each leaving every file as it was.

`tests/solve.rs` runs `rnl solve` through the library on the [solver cases](../../tests/integration/README.md), T2b and T4, and the twelve cases reviewed for 0.4 in `tests/integration/solver-0.4`: every level solved, written back into a temporary directory and read again, with no error, nothing unplaced, every decision of the solver in the record, every constraint `ok` but those that 8.5 discarded, which are `dropped`, and, fact by fact, the facts kept holding where the solution puts the objects and those discarded not; the hash still the same; and the text byte for byte the snapshot in `tests/integration/solver/solved` (`RNL_BLESS=1 cargo test -p rnl-cli --test cli solve::` writes them again after a change to the solver that is meant). These solves, and every other of the tests, have no time limit, so that they are the resolution of 8.5 exactly and the same on every run; the snapshots are what `rnl solve --solver-options time_limit=none` writes. A solve is the same twice and the same again on its own output; T4 discards what its reference says, each fact with its one group, with the hints of the statements on lines 48 to 50 of the file, and those of the low facts only with `--report`, which has the solver seek every group of that fact, the record the same, and otherwise its first group only, with a note, the report of every fact then saying that the solver did not seek them; a file of an unsupported version and a subcircuit in an included file of an unsupported version are not solved and nothing is written into them; the files read beside FILE are copied under DIR, one from outside it is named; a file is written back in its encoding; a write that fails says what it wrote before; one level alone, the levels of an included file, a file outside the directory of FILE, and the command's exit codes and output are checked too. Every case of the conformance corpus is solved, written and read again: it has the errors it has as written, without its records of the solver, no fact that its authors wrote is dropped that is not dropped there, every level solved is placed but for what its record cannot hold and what the solver leaves free, and has the input its hash says, and it comes out the same solved again; the labels of corpus 20, which the scene places axis by axis, read back where they were written. A file without a header gets one, with the version it was read in, 0.4 for a main file, and reads back without the hint; a record of the solver written with `scope=` is replaced by solving its subcircuit, in whatever file; a text that no fact places goes beside what it is attached to; the bus label of corpus 09, and in a small file a label on a wire and one on a net, that no fact reaches have no decision in the record, and read back are drawn above the middle of the bus or the wire and at the start of the net's wire, as unsolved, while a label of the wire whose y an ALIGN gives is written, its x in the middle of the wire; the ground without a name of the subcircuit of the corpus case `from-0.3/09`, on a net that nothing draws, has no decision either, and reads back unplaced, as unsolved; and `problem` hashes the options as `solve` writes them, the default with its time limit of 5 seconds and `time_limit=none` the snapshots'. Facts that contradict themselves only through the pins of a symbol and its orientations, which the runtime gives the solver (the drain and the gate of an NMOS aligned on y, an ORDER of the NMOS and the centre of its drain and its source, its drain and its source at least 5 apart on x, its gate and its drain exactly 1 apart on y), fail, each with its error line, in no list of the level but its own; the rest is solved as without them, the file is written and the command exits with 1; with no time at all they are undecided instead. Those that the runtime sees from what is written (an ORDER of one set written twice, one of a resistor and the set of it alone) it fails itself and leaves out of the problem: the solver fails nothing, the level is solved as without them, the file is written, and the command exits with 1 for the errors of the netlist, as it does on the corpus cases with errors, 12, 16 and 19. A header record after a subcircuit solved, in an included file, one whose first line is the subcircuit's, and in a main file solved a level at a time, moves to line 2, where a new header goes, and gets its version there; one in `//` in a main file whose first statement is not `simulator lang=spectre` moves above it in `*`, before the file level is written, whose record is in `*` too, and solves the same twice, as it does after its file level was solved alone; corpus 06 and 12, whose headers come after a subcircuit, read back with no new error and solve the same twice. No fact of T2b, T4 or of the corpus fails. The time limit is tested on a clock that advances one second at each reading, so that it runs out at the same point on every run: with no time at all only the facts that every object at the origin satisfies are kept, the others discarded undecided, each with its line and its warning, every fact kept holding and the record reading back without an error; T4 with 35 readings, of which the checks of its facts on their own take about 25, keeps what 8.5 keeps before its first fact left undecided, two facts discarded by then, and after it only facts that the placement reached by then satisfies; both are the same again on a fresh clock; a `PLACE(5.5, 0)` decided before the limit cuts a later fact is written as 5.5, every fact kept holding at 1e-6 where the solution puts the objects, and read back no fact kept is dropped against the record; each warning names where its fact is written; an ALIGN of three resistors placed apart names its three minimal groups, and a limit that cuts their enumeration after every fact is decided, before the first, after it or after the second, keeps the facts of 8.5, gives the groups found and says on the line of the ALIGN, and in the head of the hints by statement, that the list is not complete. The command prints its options with `time_limit=5` by default and writes the snapshot with `time_limit=none`; every other run of the command in the tests has `time_limit=none`.

See the [roadmap](../../docs/roadmap.md) for planned work.

## Manifests and project archives

A manifest supplies logical file names, their sources and the context in which to read them.
For example, to inspect a library, override its default entry, or solve a project into a new directory:

```text
rnl check --manifest library.json
rnl view --manifest library.json --manifest patch.json --entry adc/top.sp
rnl solve --manifest project.zip --with-comments -o solved
rnl check --manifest https://example.org/library.json --allow-network
```

The first input can be Format 1, 2 or 3. Later inputs are Format 3 patches, applied in
order. Each physical path retains its declaring directory or archive. A project ZIP has
`rnl-project.json` at its root. The default entry is the first entry, even if a project
opens showing a different file. Use `--entry` for a logical path or a Format 2 unit ID.
For the entry, `--format PATH=NAME` wins over `--dialect`, then the manifest format,
then detection. A setting for one file does not select the format of its includes.
A manifest's `format: "rnl"` selects the parser. Use `--format PATH=rnl` to register
a package explicitly ahead of the search paths. A package-only manifest needs no
entry for `rnl catalog --manifest packages.json`.

After redirects and relative lookup, a bare include searches the file's paths, the
ordered pool, the manifest paths and then eligible global paths. Package searches use
the same ordering, with the language's version selection rules. Auto Include uses
file-specific candidates before the shared catalog and pool, then eligible global paths.
Only an instantiated binding needs its selected interface. Format 1 still verifies every
original file's size and SHA-256 before use, including when a patch replaces a member.
Only the archive form of Format 1 applies the project's Auto Include setting.

The native reader accepts stored and deflated ZIP32 members. The limits are 5,000
project files and 1 GiB of expanded project data, excluding the manifest and directory
entries. A member, including the manifest, can occupy at most 256 MiB expanded.
The local archive input limit allows that payload, one manifest and 64 MiB of overhead.

Network access is off unless `--allow-network` is given. `--offline` explicitly
forbids it. HTTPS uses the bundled roots and accepts extra PEM roots from
`SSL_CERT_FILE`. The CLI does not follow redirects. A remote manifest cannot borrow
the local search paths of another manifest. `--confine` limits disk reads for
`check`, `dump`, `view` and `preview`. Use `solve -o DIR` for remote and archive
sources. The command checks output destinations together, including unchanged
dependencies and local sibling comments requested with `--with-comments`.
If the logical filename differs from the physical filename, the command refuses to
copy a companion comment that could still reference the old name. Keep the same
filename or omit `--with-comments`. In-place solving also refuses files shared by
multiple source paths, including hard links.

## Search paths

`rnl check top.sp --path ./models --path ./packages` searches both packages and bare include filenames. `--package-dir DIR` remains package-only. Both options participate in package directory order as written on the command line; only `--path` participates in include fallback. These options work for checks, rendering, views, previews and solving.

Includes are first resolved relative to the file containing the include. Only a filename without directory components falls back to `--path`, in order, with a hint naming the file used; explicit relative and absolute paths keep their previous meaning. Within each package directory, try `<name>.rnl`, then `<version>/<name>.rnl`, then scan the other `.rnl` files. Package names and versions always come from the `PACKAGE` header, and a conventional filename with a mismatching header warns. Filenames need not match package names, but a package directory, and `--path` as one, is searched for its `.rnl` files only: a package file of another suffix is found by name when `--format PATH=rnl` sets it, before the package directories, and a `.rnl` file set to another format is no package. A package file is of the format `rnl` (`rnl formats`), which a `.rnl` file has, and a file of another suffix whose first record starts a line, as no netlist's can, and is a header record with PACKAGE: `rnl check acme.pkg` checks it on its own as `rnl check acme.rnl` does, and a file set to `rnl` whose header has no PACKAGE is an error (16.2). A netlist that includes a package file does not read it: the include is an error, as a package file is not loaded with `.include` (2.7). Version selection follows 16.2 and copies of the same version use the first directory. User directories precede bundled packages, including user replacements of `rnl-std` (16.3). Hidden files and folders of a package directory, a name that starts with `.`, are not searched. The include fallback and filename preference are tool behavior, not changes to the language standard.

`rnl check`, `rnl dump`, `rnl view` and `rnl preview` accept `--request` and `--confine DIR`. With `--request`, `FILE` (`REQUEST.json`) is a solve request, JSON, as the WebAssembly solver takes it, instead of a netlist: its `entry`, `files`, `pool`, `package_dirs`, `search_paths`, `auto_include`, `library_prefix`, `library_edits`, `dialect` and `formats`, read as every viewer reads a request (`rnl_view::RequestFiles`), and nothing from disk. With `--confine DIR`, files are read only within `DIR`, following links: one outside it is not found. `check`, `dump` and `view` do not run the solver; `rnl preview` solves as the development server of the web viewer does, printing `{document, report, files}` where `files` are the texts the solve would write, by the paths of the request with `--request`, else by the paths the solve reads them by.

The viewers search their PATH folders by the same rule, the desktop viewer through `FsProvider` and a frontend that holds the files through `MemoryProvider`'s `package_dirs` and `search_paths`. The files a viewer shows are listed by `walk` of [`rnl-files`](../rnl-files/README.md) (`rnl_files::walk`): those of a PATH folder, as lookup finds them, and those of a folder included in the Library.


`rnl solve FILE -o DIR --profile OUT.json` writes optional timing observations separately
from all solver records. The destination must not already exist, and its parent directory must exist. It must differ from every solved output path. The file is valid JSON
from before solving begins and is replaced atomically at stage transitions and at throttled
work checkpoints (normally at most every 0.5 seconds; a single long arithmetic operation can
delay an update). A killed run retains its last snapshot. `status`, `last_updated_seconds`,
`current_stage`, `active_span`, `counts_complete` and each span's `complete` distinguish partial
work from a finished solve. A writer error makes the command fail.

Schema version 1 has `levels[]`, each with input counts, `problem_hash`, `options_canonical`,
`total_seconds`, `stage_seconds`, `metrics`, and `spans[]`. The stage times are mutually
exclusive: `resolve`, `structure`, `search`, `coords`, `route` and `score`; `tree`, the group-tree
layout; `place`, the placement of a choice of the lines layout; and `lines`, the rest of the lines
layout. Within the lines layout, `search` is listing a group's choices, `route` routing a choice,
`coords` the pass of the coordinates that merges its lines and `score` weighing it. A stage within
another counts as its own, not as the other's. Nested span times of other categories are inclusive
and must not be added to those totals.
Spans have an `id`/`parent`, a category (`stage`, `resolve_phase`, `lp`, `lex_layer`, `lines`, `tree`, `output`,
`route_net`, or `route_path`), a name, candidate ID where applicable, and counters in `metrics`.
A coordinate LP span covers one axis and its successive objectives and grid passes. LP
`variables` includes slack variables, `tableau_rows` counts defining equalities, and
`constraints` counts active lower/upper bounds (an equality is two bounds), each a high-water
mark. Rational bit maxima cover stored tableau values, bounds and coefficients at observations,
not temporary arithmetic intermediates. Missing metrics mean unobserved; peak memory is `null`
and can be collected by the process supervisor. Input host-instance counts exclude bundles.

Profiling is not a solver option and does not enter `sig2`, alter budgets, change comparisons,
or add deadline-clock reads. Disabled profiling performs no timing or number-size scans. Tests
compare complete solutions and written record bytes, including their hashes, with profiling
on/off and with deterministic clocks that stop resolution at the same check. With a real wall
clock, observation overhead can make a resolution reach its existing deadline sooner. Exact
result equality is guaranteed when neither run reaches that deadline; a reached deadline
(`deadline_reached` in level metrics) requires treating the comparison as time-dependent.
The tool never adjusts `time_limit` to conceal that boundary. Timings include observation
costs; counters and rational scans also add cost, so compare against unprofiled runs when
estimating that overhead.

The document-level `solver_total_seconds` is the sum of all level solver times.
`cli_elapsed_seconds` (also retained as `elapsed_seconds`) additionally includes interpretation,
version re-reading and record construction. Use solver time for solver-stage shares.

Router `join_retries` counts attempts for a part that already had a failed join in that net;
`failed_join_attempts` includes seed and later tree joins. These are not the number of nets left unrouted.

`disjunction_facts` counts facts with encoded unit choices; `selectors` counts those choices.
Dynamic centre/orientation alternatives are reflected in branch/node counts, not in that input count.
`deadline_reached` is explicitly zero when monitored resolution has not reached its deadline.
