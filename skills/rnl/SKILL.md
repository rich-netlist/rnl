---
name: rnl
description: Read, write, check and draw RNL (Rich Netlist) 0.4, the drawing of a schematic written into a SPICE or Spectre netlist as `@RNL` comment records. Use it when a netlist has `* @RNL` or `// @RNL` records or `.rnl` package or comment files, when reviewing schematic comments, when asked to place, wire, annotate or draw a circuit's schematic from a netlist, to pick symbols or define structures such as a differential pair or a current mirror, to move a file of RNL 0.3 to 0.4, or to check a file with `rnl check`, `@rich-netlist/runtime` or the RNL viewers. Covers the language 0.4, the standard packages of series 0.4 and the tools. For exporting Virtuoso schematics or libraries to RNL, routes to the companion rnl-virtuoso skill.
license: See LICENSE.md (MIT, CC-BY-4.0 and CC0-1.0, by file)
compatibility: Reading and writing RNL needs no tools. Checking needs the rnl command (download a core Release executable, or build from source with Rust 1.89 or later) or Node 18 or later with the npm package @rich-netlist/runtime. The optional panel helper script (scripts/panel.mjs) needs Node 18 or later and RNL Viewer 0.6.6 or later. Moving a file of 0.3 to 0.4 needs the last core release 0.5.x, whose rnl upgrade does it.
---

# RNL (Rich Netlist) 0.4

RNL is written in the comments of a SPICE or Spectre netlist. It says how the circuit is drawn as a schematic (which symbols, where things go, how wires run, what the parts mean) while the netlist alone defines the circuit. Simulators ignore the comments, so a netlist with RNL records still simulates as before. This skill covers **RNL 0.4 revision 4** (`spec-0.4-r4`), **Core 0.7.0** and **Viewer 0.7.1**. Keep `@VERSION("0.4")` and standard package version `"0.4"` in the file.

**For Format 3 inputs**, use Core or Viewer 0.7.0 or later. Keep the [manifest and its entry](references/tools.md#format-3-manifests) together when checking or solving. For a sidebar, [push a local manifest snapshot](references/tools.md#format-3-in-a-panel).

**Match the package setting before comparing drawings.** The language and package guides describe files without tool-supplied dependencies. Viewer 0.6.5 and later start with **Use Standard Package** on. The CLI and WebAssembly API default to off. For the same behavior on a plain netlist use `rnl check FILE --include-std` or `rnl solve FILE --include-std -o DIR`. For a portable new entry using standard symbols, declare the collection explicitly as below. Respect an existing version or an empty inline replacement. See [standard package selection](references/tools.md#standard-package-selection) for includes and saving.

A complete file, with the model card that a transistor needs to be drawn (a transistor is drawn by the type of its model card, so one whose card the netlist lacks is not drawn):

```spice
* Five-transistor OTA, input stage
* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-all", version="0.4")}
.model nch nmos
.subckt ota5t inp inn out vdd vss vbias
M1 x    inp   tail vss nch W=2u L=0.5u
M2 out  inn   tail vss nch W=2u L=0.5u
M5 tail vbias vss  vss nch W=4u L=1u
* @RNL {
*   %dp1 = #M1(left) and #M2(right) over #M5(tail) treated @AS $DIFFERENTIAL_PAIR_N;
*   {#M1 #M2} @ALIGN("y"), i.e., same y;
*   #M5 is turned @ORIENT("R0");
*   %g0 = $GROUND is @ATTACH to &vss;
*   net &vss has a @WIRE connecting {#M5:3 %g0::pin}
* }
.ends ota5t
.end
```

The header record says that the file is written in 0.4 and uses the standard collection. The other record says that M1 and M2 are an NMOS differential pair with M5 as its tail, that they share one y, how M5 is turned, and that the net `vss` gets a ground wired to M5. `#M1` is an instance, `&vss` a net, `#M5:3` a terminal, `%dp1` a name of the RNL, `$GROUND` a definition of the standard package and `%g0::pin` the pin of its symbol; `@NAME(…)` are keywords, and words such as `and`, `treated` and `is turned` are free text that only makes the statement read like a sentence.

## Choose a drawing approach

- **Explicit description.** Use `@PLACE` for coordinates, `@ORIENT` for orientations and `@WIRE` for wire paths. You can render a complete drawing directly.
- **Semantic solving.** Describe circuit structures, layout constraints and routing intent. Run `rnl solve` to fill in the geometry you leave open.

You can mix the two approaches, for example by fixing one wire path and letting the solver route the rest. Using one approach throughout usually gives better results. If the drawing is still hard to read after a few attempts, try the other approach.

**Choose according to the model's visual and spatial reasoning.** With strong spatial skills, try explicit description first. Otherwise, start with semantic solving. Models well suited to explicit description include GPT 6.2 sol, GPT 6.2 astra, Claude Opus 5.5, Claude Fable 5.2, Gemini 4 Carbon and Gemini 4 Neon. The same guidance applies to newer or more capable versions in those families and other models of comparable or greater overall capability.

**Describe the circuit in either approach.** Even if you place and wire everything yourself, use `@AS` to identify as many meaningful structures and roles as you can, including differential pairs, current mirrors, branches and amplifier stages. In the example above, keep the `%dp1` usage even when you specify all three positions. It tells a reviewer that M1 and M2 form the pair and M5 supplies the tail current.

**For small adjustments after solving**, copy the relevant `@PLACE`, `@ORIENT` or `@WIRE` statements out of the `type="generated"` block into your own `@RNL` record at the same level. Adjust them there. This often works better than adding ever tighter constraints to make the solver reproduce a particular detail.

## How to work

1. **Read [references/language.md](references/language.md) once, all of it**. For normative details, read the relevant sections of `spec/rnl-0.4.md` in a matching checkout or fetch the [English Markdown for revision 4](https://raw.githubusercontent.com/rich-netlist/rnl/spec-0.4-r4/spec/rnl-0.4.md). English prevails over the [Chinese translation](https://raw.githubusercontent.com/rich-netlist/rnl/spec-0.4-r4/spec/rnl-0.4.zh.md). Use the requested tag or commit if specified. See [reading the standard source](references/tools.md#reading-the-standard-source).
2. **Look every `$NAME` up in [references/packages.md](references/packages.md)** before you write it: the definitions, symbols and sets of the standard packages, which symbol an instance gets by default, and what the alias package `alias-zh` is. A name that is not there is an error; do not guess names from other EDA tools or from 0.3 (`$DIFFERENTIAL_PAIR` and `$CURRENT_MIRROR` of 0.3 are `$DIFFERENTIAL_PAIR_N`/`_P` and `$CURRENT_MIRROR_N`/`_P` in 0.4, and the collection `rnl-std` is `rnl-std-all`).
3. **Read [references/good-drawings.md](references/good-drawings.md) before you write the records.** Choose a drawing approach and plan the rails, current flow, columns, orientations and wiring. The guide also shows how to check and fine-tune a drawing and includes complete examples of semantic solving.
4. **Write the records into the netlist's comments** and leave the netlist's own lines alone. A record belongs to the level it is written in: inside a `.subckt` for that subcircuit, outside any for the file's top level. Each line of a record is a whole-line comment: the comment character in column 1 (`*`; in Spectre `//` or `*`), then nothing or one space, then the text. `*@RNL` and an indented `* @RNL` are not record lines and cut the record off.
5. **Check the file** with a tool of [references/tools.md](references/tools.md) after every change, and fix what it reports until there are no errors, no violations and no warnings. A violation is a structure that does not hold what it claims, such as a pair of two different sizes: fix the roles or take a structure that claims less. **Hints are informational suggestions, not blockers** (for example, a file without positions says some objects are left to a solver, and solved drawings may retain geometry hints): do not loop endlessly re-solving to clear every hint.
6. **Show it** when the user wants to see it. **The first time in a session the user asks to view a schematic, ask which way they prefer** before rendering or opening a viewer (unless they already named one or only one option is available): a **rendered image** (`rnl render`), the **embedded sidebar/browser panel** (if the host provides one), or a **local viewer** (desktop viewer, or web viewer if none is installed). **In an agent environment with a browser panel, usually recommend opening it in the sidebar panel** so the user can pan, zoom, inspect subcircuits and comment directly. Then follow the chosen path:
   - **Rendered image:** `rnl render FILE -o DIR` writes an SVG per drawing level (or PNG with `--png`); add `--comments` or `--comment ID --crop context` for review overlays.
   - **Agent browser panel:** **default to [ephemeral panel mode (`?shell=panel`)](references/tools.md#ephemeral-panel-mode-shellpanel-default)** (Viewer 0.6.6 or later) whenever you are unsure whether the host keeps background processes alive between turns, or whenever the user is viewing and reviewing a schematic in the panel—it stays usable offline without a resident server and works even when the file lives in a dot-prefixed scratch or worktree folder (such as `.claude/` or a hidden session directory). When Node 18 or later is available, prefer the bundled helper **[scripts/panel.mjs](scripts/panel.mjs)** (`node <skill-dir>/scripts/panel.mjs which`, `push [--install] --lang zh-CN FILE`, `exec`, `pull`; add `--install` only once downloading a Viewer is authorized)—it checks Windows `FileVersion` without launching a GUI, captures GUI-subsystem stdout safely, appends loopback hosts to `NO_PROXY`, verifies SHA-256 on install into the user cache without modifying `PATH`, and supports `--url-file` / `--url-env` so the session key stays off chat and argv. Direct `rnl-viewer --serve --panel-*` (or `rnl-viewer-local` on Linux) works when Node 18+ is unavailable; if no compatible viewer is installed (or on macOS, or when the user wants the full desktop app), follow [installing and launching the desktop viewer](references/tools.md#installing-and-launching-the-desktop-viewer). Only fall back to long-lived `--serve` (`?shell=local`) when the host is confirmed to keep background processes alive and the user wants automatic reload on disk changes. See [the local viewer in an agent's browser panel](references/tools.md#the-local-viewer-in-an-agents-browser-panel) for details (never run bare `rnl-viewer --version` or `--help` on Windows; use `rnl-viewer --serve --version`).
   - **Local desktop or web viewer:** the [desktop viewer](https://rich-netlist.github.io/rnl/en/tools.html#desktop) opens local files on Windows, Linux or macOS (an agent can [install and launch it with a file](references/tools.md#installing-and-launching-the-desktop-viewer) when requested); the [web viewer](https://rich-netlist.github.io/rnl/viewer/) can open a [link to a hosted netlist or receive text from a web page](references/tools.md#links-that-open-a-specific-netlist).

   Render or show an explicit drawing directly. If you left positions or routes for the solver, run `rnl solve` and show the solved copy, or preview the result in the Viewer. See [the CLI](references/tools.md#the-rnl-command) or [preview, apply and save](references/tools.md#preview-apply-and-save).
7. **Operate the Viewer** when asked to change the live view (such as `focus`, `set-view` or `fit`), solve there, or delete or clear comments. [Discover its commands, check its state and handle dialogs](references/tools.md#operating-the-viewer-for-the-user). To [connect to an existing desktop window](references/tools.md#connect-to-an-existing-desktop-window) built from `main`, ask the user to choose **File › Connect Agent…** (Viewer 0.7.1 requires `--agent-control` at launch).
8. **Read a review from the right source.** With tools from `main`, use [a static review bundle](references/comments.md#review-bundles) for saved files or [`panel.mjs review`](references/tools.md#review-and-refresh-a-live-session) for the displayed circuit. Check the session before editing and use `sync` to confirm a refresh. On Core 0.7.0 or Viewer 0.7.1, use the [compact summary and crop](references/comments.md#reading-a-sketch) on saved comments.

## Rules that save time

- The netlist defines the circuit; RNL cannot change a device, a parameter or a connection. If a record contradicts the netlist, the netlist wins.
- Records with `type="comment"` are remarks of a reviewer, not drawing: read [references/comments.md](references/comments.md) before you answer, resolve or write one, and change them with `rnl comment` (or `delete-comment` / `clear-comments` in an open viewer). They also hold optional comment layers (`layer`) and freehand sketches. The viewers show them over the drawing and in a Comments panel, where a person writes, sketches and answers them.
- A new solve replaces each `type="generated"` record as a whole. [Fine-tune a solved drawing](references/good-drawings.md#fine-tuning-a-solved-drawing) in your own record, using object names in place of generated references such as `%#3`. To remove the generated records, use `rnl strip-generated FILE -o OUT`.
- For a new SPICE entry using the collection, put `* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-all", version="0.4")}` after the title, before all other records. Preserve existing header settings when editing. An included file without a version inherits the including file's language version. Its header can supply a missing package to the including level (section 16.3).
- **Files of 0.3.** The core from 0.6.0 reads only 0.4. To move a file of 0.3, run `rnl upgrade FILE -o DIR` of the last core release 0.5.x (see [references/tools.md](references/tools.md#moving-a-file-of-03-to-04)), read its report, and finish by hand what it leaves as a comment; then check the result with a current core. Do not rewrite a file of 0.3 by guessing.
- Do not copy a stranger's RNL from memory or from 0.2 or 0.3 material: check each name and each keyword against the guide and the packages, and each file with a tool.
- When a message is unclear, search the standard for the keyword it names; the standard word list is `spec/rnl-words-0.4.json` in the repository, and Annex A of the standard gives each keyword's signature.

## Files

The package has three parts: the core (this page, the tools and the packages), the language guide, and the guide to good drawings with its examples.

| File | Content |
| --- | --- |
| **Core** | |
| [references/tools.md](references/tools.md) | Standard Markdown retrieval; checking and rendering tools: the `rnl` command downloaded or built from source and the npm package `@rich-netlist/runtime`; moving files of 0.3 with `rnl upgrade`; the solver's settings, such as `lines_order` and `virtual_weight`; web links and page-to-viewer text transfer; desktop viewer installation, `PATH` handling and launch; operating the Viewer via the agent API; showing schematics in an agent's browser panel (long-lived `--serve` and ephemeral `?shell=panel` modes); the VS Code viewer; and [checking for skill updates](references/tools.md#checking-for-skill-updates) |
| [references/comments.md](references/comments.md) | Comment records: their fields, layers, marks and freehand sketches, threads, answering a review with `rnl comment`, spatial inspection, and the comments in the viewers |
| [references/packages.md](references/packages.md) | The standard packages of series 0.4: packages, definitions with their roles, symbols with their pins, the default symbol rules, sets, and `alias-zh`. Generated from the package files, so it is in step with them |
| [scripts/panel.mjs](scripts/panel.mjs) | Optional zero-dependency Node 18+ helper for ephemeral `?shell=panel` sessions: finds or SHA-256-verifies RNL Viewer (0.6.6 or later) and wraps `push`, `exec` and `pull` with safe Windows stdout capture. On `main` it also discovers private Panel and control sessions for `review` and `sync` |
| [LICENSE.md](LICENSE.md) | The licences of what this package holds |
| **Language guide** | |
| [references/language.md](references/language.md) | The short guide to RNL 0.4: how to read and write a file, with examples that read without errors, and a catalogue of every standard name |
| **Good drawings** | |
| [references/good-drawings.md](references/good-drawings.md) | Choosing a drawing approach, arranging and wiring a circuit, checking the result and fine-tuning a solved drawing |
| [examples/](examples/) | The examples of the guide to good drawings, complete files drawn by constraints; each is listed in [good-drawings.md](references/good-drawings.md#examples) |

The project: <https://github.com/rich-netlist/rnl>; its site, with the standard, the gallery of the standard packages and the viewers: <https://rich-netlist.github.io/rnl/en/>. To check whether this installed skill is up to date (or update it from the published zip), see [checking for skill updates](references/tools.md#checking-for-skill-updates).

## Related skills

For exporting an existing Virtuoso schematic or library, use the companion
[`rnl-virtuoso` skill](https://github.com/rich-netlist/rnl-virtuoso/blob/main/skills/rnl-virtuoso/SKILL.md).
Read the installed skill if available; otherwise obtain its
[complete skill directory](https://github.com/rich-netlist/rnl-virtuoso/tree/main/skills/rnl-virtuoso),
including its linked references. Its instructions are maintained with the
exporter. After export, use this RNL skill to check, edit or draw the result.

For saved designs, use the companion's headless CLI on a machine with Cadence
Virtuoso and its licenses. Verify `bin/rnl-virtuoso export --help` at the
confirmed installation. Use an existing live-session connection when the user
requests that session or needs its loaded state. A bridge is optional.
Reuse a compatible exporter. Confirm the destination and obtain consent before
installing or upgrading, unless already authorized. For RNL 0.4 use an exporter
from 0.10.0 onward. Check the exported header before choosing a reader.
