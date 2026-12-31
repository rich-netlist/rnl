# runtime-wasm

The shared core as WebAssembly ([decision 0008](../../docs/decisions/0008-shared-core-per-platform-frontends.md)): [`rnl_view::build`](../../crates/rnl-view/README.md), a workspace in and a Document out, [`rnl_edit::write`](../../crates/rnl-edit/README.md), an edit transaction's ops written into a netlist, [`rnl_edit::replace::replace_records`](../../crates/rnl-edit/README.md#replacing-the-records-of-a-level), the records of one level replaced in a netlist that has records already, [`rnl_edit::comments`](../../crates/rnl-edit/README.md#comments), one change to the comment records of a file, and [`rnl_view::catalog`](../../crates/rnl-view/README.md#catalog), the symbols, definitions and sets of the packages the core has, behind a small C-style interface over linear memory, with a JSON request in and a JSON response out. The module imports nothing and needs no generated glue, so building it takes only Cargo. JavaScript modules load it, run it in a Worker and collect the files a document needs; the [web viewer](../../apps/web/README.md) uses them.

## Release version

`core-vX.Y.Z` publishes this binding as `@rich-netlist/runtime` at the root workspace version,
together with the CLI. `publish-runtime.yml` retains its filename for npm OIDC. Historical
`runtime-v0.1.0-preview.N` triggers are retired. See [release procedures](../../docs/releases.md)
for version checks, npm dist-tags and recovery. Use the manual **Core release** workflow
to rehearse without publishing.

## Building

```bash
node bindings/runtime-wasm/build.mjs
```

builds the module with the workspace's `wasm` profile, as

```bash
cargo build --profile wasm --target wasm32-unknown-unknown -p rnl-runtime-wasm
```

does, and puts it with the JavaScript modules into `dist/`, which git ignores and the web viewer copies: `rnl_runtime_wasm.wasm`, `core.js`, `worker.js`, `client.js`, `packages.js`, their TypeScript declarations with those of the Document, the snapshot and the catalog (`document.d.ts`, `snapshot.d.ts`, `catalog.d.ts`, from `rnl-view`), and a `package.json` that makes Node read the modules as ES modules. It needs Rust with the `wasm32-unknown-unknown` target and Node 18 or later. `--out DIR` writes into another directory, and `--features test-panic` builds the module the tests use.

A frontend that links the result as a package, such as Analog Canvas with pnpm's `link:`, builds it with the packages it needs and a name for it:

```bash
node bindings/runtime-wasm/build.mjs --out packages/runtime/dist --packages DIR --name @rich-netlist/runtime --version X.Y.Z
```

`--packages DIR` brings the `.rnl` files of DIR with the build: `packages.js` holds them under `/rnl-bundled/packages`, and the Worker gives them to every request, after the request's own files and package directories. A newer `rnl-std` among them is the standard package at the root (16.3). `--name` and `--version` go into the `package.json`, whose `exports` name `client.js` as the package and `core.js` as `./core`. A named package is not private, and holds the README of [`packages/runtime`](../../packages/runtime/README.md) and the licenses of what it holds: MIT for the code, CC0-1.0 for the standard packages, and OFL-1.1 for the metrics of Noto Sans SC.

A frontend built with Vite needs three settings for it, as Analog Canvas found:

- `worker: { format: "es" }`: the Worker is a module with a top-level `await`, which Vite's default format for Workers, `"iife"`, cannot bundle.
- `optimizeDeps: { exclude: [the package's name] }`: the dev server's pre-bundling moves the modules, and `new URL("./worker.js", import.meta.url)` then names a file that is not there.
- `server.fs.allow` with the package's real directory, when it is linked from outside the frontend's workspace, as `link:` does: the dev server otherwise refuses to serve `worker.js` ("outside of Vite serving allow list"). A package installed into `node_modules` does not need it.

Vite may say that `node:worker_threads` and `node:fs/promises` were left out for the browser: the modules import them only when they run in Node.

The `wasm` profile is the release profile with `opt-level = 3`, LTO, one codegen unit and no symbols; the CLI keeps the release profile. A small document takes milliseconds whatever the settings, but the readings of a large one take seconds, so the profile favours speed. The solver's module, which a page loads only to solve, is built with the `wasm-solver` profile, the same with `opt-level = "s"`, which favours size.

On a large document (about 26k instances, its entry with one subcircuit nothing calls, written in another file), opened in the web viewer in headless Chromium, with Rust 1.97 on Windows 11, median of 6 runs. The first two columns are the core's own time; the others, the time until the drawing is shown:

| Settings | Size (bytes) | gzip, level 9 | Outline | Reading of the largest level's file | Open the entry, up to that level's drawing | Open that level's file |
| --- | --- | --- | --- | --- | --- | --- |
| `opt-level = "s"` | 4,577,652 | 1,379,912 | 238 ms | 2,858 ms | 3,648 ms | 2,771 ms |
| `opt-level = 3`: the `wasm` profile | 5,801,200 | 1,858,456 | 203 ms | 2,360 ms | 3,128 ms | 2,436 ms |

Measured earlier on a smaller core with Rust 1.97 and Node 24 on Windows 11, building each of the 24 files of the conformance corpus once from memory, where `opt-level = "z"` saved another 63 KB compressed but took a third longer to build:

| Settings | Size (bytes) | gzip, level 9 | The 24 files |
| --- | --- | --- | --- |
| `--release` (`opt-level = 3`) | 1,817,885 | 548,195 | 63 ms |
| `opt-level = 3`, LTO, one unit, no symbols | 1,433,823 | 502,843 | 61 ms |
| `opt-level = "s"`, LTO, one unit, no symbols | 1,198,139 | 406,793 | 72 ms |
| `opt-level = "z"`, LTO, one unit, no symbols | 1,016,022 | 343,232 | 98 ms |

The module uses the WebAssembly features the target enables by default: bulk memory, sign extension, non-trapping float-to-int conversion, multiple values, reference types and mutable globals. Chromium 109, Safari 16 and Node 18 have them all.

## The interface

The exports, in [`src/lib.rs`](src/lib.rs). Addresses and lengths are `i32`; read them as unsigned (`>>> 0`).

| Export | |
| --- | --- |
| `memory` | The module's memory. |
| `rnl_request(len)` | Make room for a request of `len` bytes, and return where to write it. |
| `rnl_build()` | Answer the request written there, and return the length of the answer. |
| `rnl_response()` | Where the answer is. It stays there until the next call. |
| `rnl_panic_len()`, `rnl_panic_message()` | The length of the message of the panic that stopped the last call, 0 when there was none, and where it is. |
| `rnl_alloc_failed()` | The size in bytes of an allocation that failed in the last call, 0 when none did. |

A call writes the request as UTF-8 JSON, calls `rnl_build`, and reads the answer as UTF-8 JSON. The request:

```json
{
  "entry": "/w/top.sp",
  "files": { "/w/top.sp": "* top\n.include \"lib/parts.inc\"\n...", "/w/lib/parts.inc": "..." },
  "package_dirs": ["/w/packages"],
  "dialect": "spice",
  "std": true
}
```

| Field | |
| --- | --- |
| `entry` | The path of the file to open, as the frontend names it. Required. [`rnl-view`](../../crates/rnl-view/README.md) says how to name the files of a workspace: by rooted paths, such as `/w/top.sp`, or by absolute ones. |
| `files` | The texts of the workspace by path, the entry's among them. Paths are read as the runtime reads them: `\` as `/`, and without `.` and `..`. |
| `package_dirs` | The directories, among the paths of `files`, whose `.rnl` files are packages found by name (16.2), in order, after the `pool`: in each, `NAME.rnl` first, then its other packages, those of its version folders among them, as the CLI's `--package-dir` and `--path` search a folder. |
| `search_paths` | The directories, among the paths of `files`, searched in order for a bare include name that is not beside the file that includes it, after the `pool`: `DIR/NAME` in each, not a file of that name in its sub-folders, as the CLI's `--path`. Also accepted by write, replace-records and comment (`edit_comments`) requests, and by the solver's module. |
| `dialect` | `"spice"` or `"spectre"`, instead of guessing from the entry. |
| `std` | Allow the standard package that `include_std` adds (16.3); true when not given. False disables `include_std`, but the packages a file names with USE-PACKAGE stay in effect. |
| `include_std` | Add the standard package `rnl-std-all` to a main file whose header record has no USE-PACKAGE of it (16.3); a file of 0.4 has no implicit standard package. False when omitted. Also accepted by write, replace-records, comment (`edit_comments`) and catalog requests. Writing the main file persists the selected package version in its header; writing an included file does not. |
| `std_version` | The version of the standard package that `include_std` adds, such as `"0.4"`, instead of the newest of the series written in the file's language version; a version pinned in a header record still comes first (16.3). By the language version when not given. |
| `ignore_circuit` | Let a record of the solver whose `circuit` no longer matches its level take effect all the same, with no hint (17); false when not given. The language reading is that such a record takes no effect, and the Document gives the hint `generated-circuit-changed` for it, which a viewer may offer this option on. |
| `svg` | Whether each level's SVG is written; true when not given. |
| `primitives` | Whether each level's primitives are given; false when not given. |
| `flylines` | Whether each level's flylines (13.3, 13.7) are drawn in its SVG and primitives, those of every net, to check what is not wired; false when not given. Drawn, each is a group of class `flyline` in the SVG, which a viewer can also hide by that class, with the `data-id` of its hit, of kind `flyline`, which stands for its nets as a wire's does. |
| `hints` | Whether each level gets its geometry hints, `hints`, as `rnl check` prints them: `{kind, code, severity, message, file, file_index, line}`, `code` the number of the kind, such as `"RNL7003"`, such as where wires look joined; false when not given, and experimental. |
| `status` | Whether each level gets its solve status, `solve`, what a frontend decides from whether to solve it ([`rnl-view`](../../crates/rnl-view/README.md)); false when not given. |
| `constraints` | Whether each level gets its constraints after expansion, `constraints` ([`rnl-view`](../../crates/rnl-view/README.md#the-constraints-of-a-level)); false when not given. Experimental. |
| `lazy_unplaced` | Whether the Document leaves out the drawings of the objects without a position, `Level.unplaced[].svg` and `primitives`, which the core keeps to give on request ([below](#drawings-of-the-objects-without-a-position)); false when not given. |
| `parts` | `{"drawing", "host", "model"}`: the parts of the editor interface's snapshot to give ([`rnl-view`](../../crates/rnl-view/README.md#snapshots)), the Document unless `drawing` is false, each level's host circuit and model when they are true. With it, the answer is a snapshot. |

Fields the core does not know are ignored, so that a frontend can ask for an option that an older core does not have. So is `draft`, which earlier cores accepted with no effect. The core reads the language 0.4 alone, and a main file without a header record in 0.4 (16.1): a file of 0.2 or 0.3 is of an unsupported version, none of its RNL is interpreted, and its error, RNL2102 `version-unsupported`, says that core 0.5.7 reads it and that its `rnl upgrade` writes it in 0.4. The answer is `{"document": ...}`, the Document of `rnl-view` as `rnl view` prints it, or with `parts` `{"snapshot": ...}`, as `rnl snapshot` prints it; or `{"error": "..."}` when the request is not JSON of this shape or the entry is not among the files. `Document.missing` lists the files the core asked for and did not get; give them and build again. Besides the `box`, `pin` and `wire` hits of each level, `Level.hits` has `label` hits, one for each text attached to an object, which stand for the instance or net the text is attached to (and for nothing when it is attached to something else, such as a terminal), and a `box` has a `name` when it is a usage the netlist names ([`rnl-view`](../../crates/rnl-view/README.md)); both are new, and a frontend that does not know them ignores them.

A panic aborts, which traps: the call throws in JavaScript, with a `WebAssembly.RuntimeError`. The binding's panic hook keeps the message first, as `panicked at FILE:LINE:COL:` and the message on the next line, where `rnl_panic_len` and `rnl_panic_message` find it. Running out of memory aborts too, without a panic: the binding's allocator, which passes every allocation on to the system's, notes the size of the one that failed for `rnl_alloc_failed`. The instance must not answer another request; make a new one from the same module. Built with the Cargo feature `test-panic`, the core panics with the message in a request's `panic` field, and allocates until no memory is left when its `out_of_memory` field is true, for the tests.

The request, the answer and the panic message are buffers owned by the module, in statics, so the exports need no unsafe code: the caller writes only into the room `rnl_request` made. The only unsafe code is the allocator's.

### Unified manifests and build contexts

`manifest-api.js` re-exports the standalone functions of `manifest.js`. Its synchronous
`parseManifest`, `validateManifest` and `mergeManifests` take a loaded core as their first
argument. See [the runtime API](../../packages/runtime/README.md#unified-manifests) for
examples and the host's responsibilities. The wire request is
`{ manifest: [{ manifest: jsonText, options }, ...] }`. The answer contains either
`manifest` or `manifest_error` with `kind`, `message` and an optional `file`.

The fields of `BuildContext` in `core.d.ts` are top-level request fields. With an entry,
`catalog` holds per-file definition hints. Without an entry it asks for the package catalog.

### Writing

A request with a `write` field writes an edit transaction's ops into a netlist ([`rnl-edit`](../../crates/rnl-edit/README.md)), and builds what was written:

```json
{
  "write": { "dialect": "spice", "netlist": "\n.subckt rc VSS\n...", "author": "analog-canvas", "ops": [] },
  "svg": false,
  "primitives": false
}
```

The netlist is the entry, under `/rnl-edit/netlist.sp`, or `.scs` for Spectre; a `file` in `write`, the name the netlist is saved under, such as `"file": "top.net"`, puts it under that name instead, so that a Spectre netlist that is not a `.scs` file is read in the SPICE mode up to its `simulator lang=spectre`, and its header and records go where that reading keeps them (2.2). A request without it writes as before; `files`, `package_dirs`, `std`, `std_version`, `svg`, `primitives`, `flylines`, `hints` and `status` are a build's. The answer is `{"written": {"text": "...", "document": ...}}`: the netlist with the records written, and its Document, whose `diagnostics` say how the records read. An op that cannot be written is `{"error": "op 3 (set): ..."}`.

### Replacing the records of a level

A request with a `replace_records` field replaces the records of one level of a netlist that already has RNL records, in the file that holds the level ([`rnl_edit::replace::replace_records`](../../crates/rnl-edit/README.md#replacing-the-records-of-a-level)), and answers the new text of that one file:

```json
{
  "replace_records": { "level": "amp", "records": "@RNL(author=\"analog-canvas\") {\n  #R1 @PLACE(2, 2)\n}\n" },
  "entry": "/w/top.sp",
  "files": { "/w/top.sp": "* top\n.include \"lib/amp.inc\"\n...", "/w/lib/amp.inc": ".subckt amp in out\n..." }
}
```

`level` is the title of the level: a subcircuit name, which compares by the case rule of its dialect, or the name of a file for a file level. `records` is RNL source without comment markers, one or more `@RNL(...) {...}`, the level's whole new drawing; empty, it only takes the old ones out. The netlist is read from `entry` among `files`, as a build reads it, and `pool`, `package_dirs`, `dialect`, `formats`, `std` and `std_version` are a build's. Every record of the level in its file goes, the authored ones and the solver's (`type="generated"`, and one written for the level with `scope=` above it in the same file), but a header record; the new records are written at the end of the level's own text, behind the comment marker the file uses for RNL, in the file's line endings. The header record, the records of every other level and every other byte stay, and no other file changes. The answer is `{"replaced": {"path": "/w/lib/amp.inc", "text": "...", "removed": 1, "added": 1}}`: the path of the file as the workspace names it, normalized, its new text, and how many records went and came. The caller writes the file.

It refuses, with `{"error": "RNL8405 writeback-replace-region-encrypted: ..."}`, a message that begins with the number and the short name of the kind of the refusal ([`diagnostics.json`](../../crates/rnl-runtime/data/diagnostics.json)), and gives no text, when:

| Kind | When |
| --- | --- |
| `RNL8403 writeback-replace-level-not-found` | no level has the title; the message lists the titles there are |
| `RNL8404 writeback-replace-level-ambiguous` | several levels have it, such as subcircuits of one name in two files |
| `RNL8405 writeback-replace-region-encrypted` | the level has no place for a record, as its own text lies in a region written to be encrypted (`.prot` ... `.unprot`), where a record is gone once the region is encrypted (2.2); the message gives the lines of the region |
| `RNL8406 writeback-replace-region-excluded` | the same in a host region excluded from writing, such as a control block |
| `RNL8407 writeback-replace-section-not-found` | the same in a library section that the netlist selects and the file lacks |
| `RNL8408 writeback-replace-before-header` | the records would come before the header record of their file, which stays the first record (2.8) |
| `RNL8409 writeback-replace-version-unsupported` | the file declares a language version this reading does not interpret, so that no record of it can be checked (16.1) |
| `RNL8410 writeback-replace-records-unread` | the records given do not read: the netlist is read again with the new text, and the message names the lines, as the records given count them, of the errors in the new lines, or says that the text holds no record |
| `RNL8411 writeback-replace-reread-differs` | the file does not read back with the records as given |

An entry that is not among the files is `{"error": "cannot read /w/top.sp"}`. A file of a language version other than 0.4 is refused with RNL8409.

### Comments

A request with an `edit_comments` field makes one change to the comment records (2.10) of the file at `entry`, at the user's request ([`rnl_edit::comments::edit_comments`](../../crates/rnl-edit/README.md#comments)), and answers the new text of that one file:

```json
{
  "edit_comments": { "op": "add-comment", "anchor": "#M1", "text": "Why 4u?", "by": "reviewer" },
  "stamp": { "seconds": 1796812285, "seed": 1 },
  "entry": "/w/review.sp",
  "files": { "/w/review.sp": "* comments for amp.sp\n.include \"amp.sp\"\n...", "/w/amp.sp": "* amp\n..." }
}
```

The change is one of the ops of `rnl-edit`, by its name: `add-comment` (`level`, `scope`, `anchor`, `text`, `by`, `layer`, `marks` and `marks_at`, requiring text or marks; `marks_at` is `anchor`, the default, for points that are offsets from where the anchor is drawn, or `scene`, for points in the coordinates of the level, which the change makes offsets from where the anchor is drawn and refuses, RNL8419, when it is not found or has no position), `reply` (`to`, `text`, `by`), `set-status` (`id`, `status`, `open` or `resolved`), `edit-text` (`id`, `text`) and `delete-comment` (`id`), which takes the comment out with its whole thread: every comment record of the file that answers it, or answers one of those, and so on. `stamp` is the caller's, as the module has no system time and no randomness: `seconds`, the time of the change in whole seconds since 1970-01-01 UTC, written to the minute as `time=` of a new comment or `modified=` of a changed one, and `seed`, a whole number the `id` of a new comment is drawn from; the same request gives the same answer. The file is read from `entry` among `files` as a build reads it, and `pool`, `package_dirs`, `search_paths`, `dialect`, `formats`, `std` and `std_version` are a build's. Only the comment records named change, and every other byte of the file stays, line endings included. The answer is `{"commented": {"path": "/w/review.sp", "text": "...", "id": "k3f9ab", "replies": 0}}`: the path of the file as the workspace names it, normalized, its new text, the `id` of the comment written or changed, and the replies deleted with it, 0 for every change but a delete. The caller writes the file.

A refusal gives no text. It is an error with the kind as fields, as a write's is: `{"error": "RNL8412 writeback-comment-not-found: no comment record has the id k3f9ab in review.sp", "code": "RNL8412", "name": "writeback-comment-not-found", "diagnostics": []}`. The kinds are those of `rnl-edit`: RNL8412 to RNL8417, RNL8403 for a level not found, RNL8604 for a comment without text or marks or a reply without text, and RNL8603 for a request that is not one, such as one without `stamp`. An entry that is not among the files is `{"error": "cannot read /w/review.sp"}`.

To replace strokes, pass `edit_comments: {op: "update-comment", id, marks, layer, text}`. Only the fields supplied change. `marks_at` works as on add. Empty `marks: []` removes all strokes, `layer: ""` resets the layer, and `text: ""` removes the text if there are still marks. This sets `modified` and keeps the comment's identity, replies, creation metadata, status and extension fields.

### Inspect comments on demand

```js
const rows = await core.commentSummary(request, { layer: "red" });
const bundle = await core.commentSummary(request, { layer: "red", with_marks: true, with_context: true });
const [picture] = await core.commentSvg(request, { id: "k3f9ab", crop: "context" });
```

Core 0.7.1 adds two independent boolean options to `commentSummary`. Both
default to false, preserving the compact summary from Core 0.7.0.
`with_marks` adds each comment's `marks`, including the reconstructed
`statement` and absolute `scene_points` (null without an origin).
`with_context` adds `context.objects` to each comment and `revision` to each
level. See [review bundles](../../skills/rnl/references/comments.md#review-bundles)
for fields and excerpt limits. These options also work inside raw `comment_summary`.

Both methods accept the normal build input and a filter with optional `id`, `source`, `level`, `host` and `layer`. The raw requests add `comment_summary` or `comment_svg` containing this filter. The answer under the same key is an array of `{level, host, comments, revision?}` or `{level, host, svg}`. Pictures also take `dark: true` and `crop: "context"` (requires a unique id). The calls are synchronous on `loadCore` and asynchronous on `startCore`. A normal build only adds optional comment metadata and bounds. See [comment inspection](../../crates/rnl-view/README.md#comment-inspection) for geometry and limits.

A request `{"comment_file": {"source": "amp.sp", "dialect": "spice"}}` answers `{"comment_file": "..."}`, the text of a new comment file for the netlist `source`, a path from the comment file, in `dialect`, `spice` or `spectre` ([`rnl_edit::comments::comment_file`](../../crates/rnl-edit/README.md#comments)): a title, the include of the source and the header record. The core knows no name for a comment file; the caller chooses where it goes. A dialect that is neither is refused with RNL8602, as an error with the kind as fields.

### Outline

A build request with `"outline": true` gives the outline of the entry instead of its Document ([`rnl_view::outline`](../../crates/rnl-view/README.md#outline)): its files, its levels and the subcircuits each calls, the language version and packages of each file, the roots and global nets, and the diagnostics of reading the netlist, with no RNL interpreted. The fields that say how to read the files are a build's, `entry`, `files`, `pool`, `dialect`, `formats`, `auto_include` and those of the library; those that say how to draw are ignored. The answer is `{"outline": ...}`, declared as `Outline` in `document.d.ts`, or an error as for a build. `Outline.missing` lists the files the core asked for and did not get, as `Document.missing` does, the package files that records name by `path=` among them, and `collectOutline` reads them as `collect` does.

### One file of a document

A build request with `"file"` set to a file of the document, as the document names it (`OutlineFile.path`), reads that file alone in the context of the entry and gives `{"file": ...}`, its `FileResult` ([`rnl_view::build_file`](../../crates/rnl-view/README.md#one-file-of-a-document)): the Document of the file's levels, where the subcircuits they instantiate are defined, and what the result depends on, the hashes of the files and packages it read. The other fields are a build's; with `lazy_unplaced` the drawings are kept as for a build. A request with `"symbols"` set to a file gives `{"symbols": ...}`, the symbols the file's subcircuits give themselves, what the levels that instantiate them use. A file the document does not have is an error, unless the document misses files: then the answer has no level and lists them in `missing`. `collectFile` reads what `missing` lists as `collect` does. A Worker reads the packages again for each request; later versions keep them, so a frontend keeps one Worker for a run of these requests.

An outline or file request with `"cache": true` reads through the module's reading cache ([`rnl_view::ReadingCache`](../../crates/rnl-view/README.md#the-reading-cache)): the host document the last such request read is taken when every file it read reads the same, and kept for the next, so that the outline and the files of the document shown are read from one host document. The objects of the authored records that the last such request counted are kept too, and taken by the next that would count them of the same. The answer is the same as without. A request without `cache` neither takes from the cache nor changes it, so the Library's checks and requests about other entries leave it as it is. `"forget": true` drops what the cache holds before the request is answered.

A file request with `"cache": true` and without `hints` keeps its reading in the cache. A request with `"hints_of"` set to that file then gives `{"hints": ...}`, declared as `FileHints` in `document.d.ts`: the hints of each level of the file by its `host`, as `Level.hints` would have them with `"hints": true`, every level with a list, empty when it has none ([`rnl_view::file_hints_cached`](../../crates/rnl-view/README.md#the-reading-cache)). It is not read again: the fields that say how to read the files must be those of the file request, and every file that reading read must read the same. The reading is given up after, so it gives them once. When the cache keeps no such reading, the answer is `{"error": "not kept"}`, and the frontend asks for the file with `"hints": true`.

A file request can ask for a smaller answer. With `"texts": false`, each `SourceFile.text` is empty but those of the bundled packages, and the frontend puts back the texts of the files it gave. With `"spans": false`, `"cache": true` and no `hints`, `Document.spans` is empty and the spans are kept with the reading; without the cache, or with `hints`, the answer has them. A request with `"rest_of"` set to that file then gives `{"rest": {"spans": ..., "hints": ...}}`, declared as `FileRest`: the spans as `Document.spans` has them, and the hints as `hints_of` gives them. It needs what `hints_of` needs, and the spans kept; it gives up the reading, and answers `{"error": "not kept"}` otherwise. Requests without these fields are answered as before.

### Catalog

A request with a `catalog` field lists the symbols, ordinary definitions and sets of the packages the core has ([`rnl_view::catalog`](../../crates/rnl-view/README.md#catalog)): the bundled ones, the standard series, and the frontend's own, those of `package_dirs` among `files`, as a build finds packages by name:

```json
{
  "catalog": { "packages": ["rnl-std-basic", "rnl-std-logic"], "all_versions": false },
  "files": { "/w/packages/acme.rnl": "..." },
  "package_dirs": ["/w/packages"]
}
```

`catalog.packages` keeps only the packages of these names, every package when it is not given; of each name only the newest version is listed, whatever language version its file is written in, and every version with `catalog.all_versions`. `files`, `package_dirs`, `std`, `include_std` and `std_version` are a build's: each package file is read as `rnl check` reads it, checked on its own (2.7) with the options of a build (16.3). The answer is `{"catalog": {"packages": [...], "symbols": [...], "definitions": [...], "sets": [...]}}`, the catalog `rnl catalog` prints, declared in `catalog.d.ts`; a symbol comes with its pins in terminal order, its box and its labels, as the drawings have them:

```json
{ "symbol": "$RESISTOR", "package": "rnl-std-basic", "version": "0.4", "file": "rnl-std-basic.rnl", "definition": null,
  "pins": [{ "terminal": "p", "at": [0, 2], "direction": "up" }, { "terminal": "n", "at": [0, -2], "direction": "down" }],
  "box": [-1, -2, 1, 2],
  "labels": [{ "key": "name", "text": "${name}", "at": [0.95, 0.25], "halign": "start", "valign": "baseline" },
             { "key": "value", "text": "${value}", "at": [0.95, -1.2], "halign": "start", "valign": "baseline" }] }
```

### Drawings of the objects without a position

A netlist whose objects have no position yet lists every one of them in `Level.unplaced`, each with its symbol drawn alone, about 1.3 KB of SVG: for tens of thousands of devices that is tens of megabytes in a Document that a viewer shows a screenful of. A build with `lazy_unplaced` leaves the drawings out, and the Document is the one without them in every other way; the core keeps them until the next build that asks for it, and a request with a `drawings` field gives those of some objects:

```json
{ "drawings": { "level": 0, "items": [18, 19, 20], "names": ["Rn16", "Rn17", "Rn18"] } }
```

`items` are places in `levels[level].unplaced`, and `names`, which may be left out, the objects' names as the Document lists them: the core refuses a request whose names are not those of the build it kept, so that one about a Document that was built since is not answered with the drawings of other objects. The answer is `{"drawings": [{"svg": "..."}, ...]}`, one for each item in the order asked, each holding the `svg` and `primitives` that the Document carries when the build is not lazy and the request's `svg` and `primitives` ask for them (`UnplacedDrawing` of `document.d.ts`), or an error: no build kept drawings, the level or an object is not there, or the names are not those of the build. The web viewer asks for the rows its Not drawn list adds, when they are added.

### Formats and the built-in packages

A request with a `formats` field and no `entry`, `{"formats": {"detect": {"/w/a.inc": "* a\n"}}}`, gives `{"formats": {"list": [...], "detected": {...}}}`: the formats a file can be read with, as [`rnl_view::formats`](../../crates/rnl-view/README.md) lists them, and the format each file of `detect` has by its path and text when none is set. Each format gives its `extensions`, how a file is read in it, and `listed` and `entries`, the suffixes of its files a frontend lists and those of them that are netlists opened on their own. Every viewer lists files by them.

A request with a `bundled` field and no `entry`, `{"bundled": true}`, gives `{"bundled": {"<bundled>/0.4/rnl-std-all.rnl": "...", ...}}`: the bundled packages a frontend lists among its built-in ones, by path with their texts, all but those of a draft series ([`rnl_view::bundled_listed`](../../crates/rnl-view/README.md)). The web viewer's build writes them into its `libraries/bundled.json`. `core.js` and `client.js` give them as `bundled()`.

### Folders included

A request with a `folders` field and no `entry`, `{"folders": {"paths": ["/lib/top.sp", "/lib/sub/cell.inc", "/lib/.git/x.sp", "/alone.sp"]}}`, gives `{"folders": {"files": [...], "truncated": [...], "limit": 2000}}`: of the files of folders as a browser gives a folder chosen or dropped, those the Library lists, as every viewer lists a folder included ([`rnl_view::folder`](../../crates/rnl-view/src/folder.rs), which the desktop app and the local program walk a folder on disk with too).

- Each path is `/`-separated, and a leading `/` is not a part. Its first part is the folder included: `/lib/sub/cell.inc` is a file of the folder `lib`.
- A path of one part is a file given alone, such as one dropped beside a folder. It is kept when its suffix is one a frontend lists, and is not walked.
- Each folder is walked on its own, with a limit of its own:
  - nothing hidden is taken (a part that starts with a dot);
  - folders are entered down to 8 levels below the one included;
  - a file is taken by its suffix;
  - no more than `limit` files are taken, those met first: a folder's files by name, then the folders in it by name, depth first.
- `truncated` names the folders that had more files than `limit`, each listed in part.
- `files` are the paths kept, as given, sorted part by part as paths sort.
- The answer is a [`rnl_view::folder::Listing`](../../crates/rnl-view/src/folder.rs). The desktop app and the local program list a folder on disk in the same shape (`rnl_files::walk::folder_files`), and every viewer says the folders listed in part with one sentence of the page (`apps/viewer-ui/incoming.js`).

`core.js` and `client.js` give it as `folders(paths)`. The worker sends it no package files.

### PATH folders

A request with a `path_listing` field and no `entry`, `{"path_listing": {"dir": "/C:/lib", "paths": ["top.rnl", "0.3/", "0.3/cell.rnl", "sub/", "sub/x.sp", ".git/"], "subfolders": true}}`, gives `{"path_listing": {"dirs": ["/C:/lib", "/C:/lib/sub"], "files": ["/C:/lib/0.3/cell.rnl", "/C:/lib/sub/x.sp", "/C:/lib/top.rnl"], "truncated": false}}`: what a PATH folder lists, as every viewer lists one ([`rnl_view::path_folder`](../../crates/rnl-view/src/path_folder.rs)), from the paths of what is below it as a host that walks the disk itself gives them.

- `paths` are `/`-separated and relative to `dir`, a folder's ending in `/`. A path with a leading `/`, an empty part, `.` or `..`, or a hidden part (one that starts with a dot) is left out.
- `dirs` are the folders lookup searches, in order, each a package directory and a search path: `dir`, then, with `subfolders`, those below it, depth first by name, up to 500. A hidden folder is not one of them, nor a version folder (one named by a version number), which lookup reads with its parent.
- `files` are the packages and netlists of each folder of `dirs`, and those directly in its version folders, that a viewer lists by their suffixes, named `dir/path` and sorted part by part as paths sort.
- `truncated` says whether there were more sub-folders than are listed.
- Give `dir` in the form the host wants back. It is joined to relative paths with `/`.
- That a folder is entered through no link, and that a file's link does not lead out of `dir`, is for the host to see to. The desktop app and the local program walk a PATH folder on disk with the same rules (`rnl_files::walk::path_listing`), and give the same folders and files.

`core.js` and `client.js` give it as `pathListing(dir, paths, subfolders)`. The worker sends it no package files.

### Preparing an edited main file for saving

`prepareSave(request)` on the core or its Worker takes a build request with the edited entry text and its dependencies. The JSON operation is `prepare_save: true` and its response is `{ prepared: string }`. It returns the entry text with the reference selected by `include_std` written into the header (16.3), or the unchanged text if none was added. It performs no I/O. Keep the original text for disk conflict checks. Use this operation only when saving the main file, never to promote an included file to an entry.

## JavaScript modules

ES modules in [`js/`](js/), with no dependencies. They keep to the browser baseline of decision 0008, Chromium 109 and Safari 16, and run in module Workers and in Node 18 or later.

| Module | |
| --- | --- |
| `core.js` | `loadCore(wasm)` loads the module, given by URL, as a `Response`, as bytes or as a `WebAssembly.Module`, and returns `{ build(request), snapshot(request), outline(request), buildFile(request), symbols(request), write(request), replaceRecords(request), editComments(request), commentFile(source, dialect), catalog(request), drawings(request), respond(request) }`. `build` calls the core synchronously and returns the Document, or throws an `Error` with the core's message; `snapshot` returns the snapshot of a request with `parts`, `outline` the outline of a request's entry, `buildFile` the reading of a request's `file`, `symbols` the symbols of a request's `symbols`, `write` `{ text, document }` for a write request, `replaceRecords` `{ path, text, removed, added }` for a replace-records request, `editComments` `{ path, text, id, replies }` for a comment change, `commentFile` the text of a new comment file, `catalog` the catalog for a catalog request, and `drawings` the drawings of a drawings request, in the same way; `respond` returns the core's answer as it gives it. After a trap they throw `The core stopped:` with the panic message, or with how much memory the core had when it ran out, and make a new instance for the next call. A build blocks while it runs, so a page runs the core in a Worker. `requestText(request)` is the JSON the core reads: what `JSON.stringify` makes of the request, with a lone surrogate, which the core's JSON reader refuses, made U+FFFD, as `TextEncoder` makes it. The calls take a request as an object or as this text. |
| `worker.js` | A module Worker that loads `core.js` and the module next to it, and answers each message `{ id, request }`, the request an object or its `requestText`, with `{ id, document }`, `{ id, outline }`, `{ id, file }`, `{ id, symbols }`, `{ id, snapshot }`, `{ id, written }`, `{ id, replaced }`, `{ id, commented }`, `{ id, comment_file }`, `{ id, catalog }`, `{ id, drawings }` or `{ id, error }`. A message `{ id, request, paths }` gives only the texts of the files the Worker does not hold: it keeps the texts of the last such message, and the request's `files` are those of `paths`, in that order, each with the text given or the one kept, as `client.js` sends a request with files. Every request gets the packages of `packages.js`, a catalog request too; a drawings request, which is about the build before it, gets none, nor does a comment-file request, which reads no file, and neither does an outline request, which loads no package, unless its entry is one of them. |
| `packages.js` | The packages the build brings, as `build.mjs --packages` fills it in: none in the web viewer's. |
| `version.js` | `coreVersion` and `fileResultFormat`: the version of the core with its commit and the version of the shape of its readings of one file, as `FileResult.inputs` gives them, for a frontend to key what it keeps before it loads the module. `build.mjs` writes them as the module it builds gives them; they are null in the sources. `client.js` exports them too. |
| `client.js` | `startCore(options)` starts `worker.js` in a module Worker, or a worker thread in Node, and returns `{ build(request), snapshot(request), outline(request), buildFile(request), symbols(request), write(request), replaceRecords(request), editComments(request), commentFile(source, dialect), catalog(request), drawings(request), terminate() }`; `build` sends the request's `requestText`, so it takes what `loadCore`'s `build` takes, such as a `Proxy` of a framework's state, and returns a promise of the Document, `snapshot` a promise of the snapshot, `outline` a promise of the outline, `buildFile` and `symbols` promises of the reading of a file and of its symbols, `write` a promise of `{ text, document }`, `replaceRecords` a promise of `{ path, text, removed, added }`, `catalog` a promise of the catalog, and `drawings` a promise of the drawings of the objects a build with `lazy_unplaced` kept. Of a request with `files`, the Worker is sent only the texts it does not hold from the request before, with the paths of all of them: the texts of a large document are not written out and sent again for each request, and the core reads the same request. The Worker's URL is written out in full, `new Worker(new URL("./worker.js", import.meta.url), { type: "module" })`, so that a bundler such as Vite finds the Worker and bundles it; `options.worker` names another. `collect(core, request, read)` builds a document with the files it needs: given the files known so far in the request and `read(path)`, which returns a file's text or null, it reads what `Document.missing` lists that it did not try yet, and builds again, until nothing new can be read. It returns the last Document and the files it used. The core is either `startCore`'s or `loadCore`'s. `collectOutline(core, request, read)` does the same with the outline, and returns `{ outline, files }`; `collectFile(core, request, read)` with the reading of the request's `file`, and returns `{ result, files }`. `decodeText(bytes)` makes a file's text from its bytes as `rnl` does: UTF-8 without a byte order mark, or Latin-1 when the bytes are not UTF-8. |
| `core.d.ts`, `client.d.ts` | TypeScript declarations of `core.js` and `client.js`, written by hand, with the requests and the ops a write takes; the Document, the snapshot and the catalog they answer are in `document.d.ts`, `snapshot.d.ts` and `catalog.d.ts`, generated from `rnl-view`'s types. |

A frontend gives `collect` its own reading: files the user dropped, a folder, or files under a URL. It decodes the bytes it reads with `decodeText`, not with `Response.text()` or a `TextDecoder`, so that a Latin-1 netlist gives the Document the CLI and the desktop viewer give. Packages found by name are never missing, so it gives the files of its package directories in the request.

```js
import { collect, decodeText, startCore } from "./client.js";

const core = startCore();
const base = "https://example.org/netlists/";
const read = (path) => fetch(new URL(`.${path}`, base)).then((r) => (r.ok ? r.arrayBuffer().then(decodeText) : null));
const { document, files } = await collect(core, { entry: "/top.sp" }, read);
```

## Publishing

[`publish-runtime.yml`](../../.github/workflows/publish-runtime.yml) listens to `core-vX.Y.Z`
and calls `core-release.yml` to build and test all CLI platforms and the npm tarball at the
workspace version. After every check passes it publishes the tarball as
[`@rich-netlist/runtime`](https://www.npmjs.com/package/@rich-netlist/runtime), smoke-tests
that version from npm, then publishes the core's GitHub Release. Only `legacy-0.3`
leaves the GitHub Latest pointer unchanged. The repository
variable `CORE_NPM_DIST_TAG` must be explicitly set to the user-approved `next`, `latest` or `legacy-0.3`.
`runtime-v*` tags no longer trigger publishing, and manual dispatches never publish.

npm trusted publishing remains bound to repository `rich-netlist/rnl` and workflow
`publish-runtime.yml`, with OIDC and no stored npm token ([decision 0003](../../docs/decisions/0003-npm-scope.md)).
The filename must not change. Historical npm-only `0.1.0-preview.N` releases remain
available; new npm versions match the core, independently of Viewer and the language.

Install a chosen published version, replacing X.Y.Z, and configure Vite as above:

```bash
npm i @rich-netlist/runtime@X.Y.Z
```

A bare npm install follows `latest`. Use `legacy-0.3` for the last 0.3 reader (0.5.7).
See [release procedures](../../docs/releases.md)
for manual rehearsals, release approval and the recovery needed if npm succeeds before
the registry smoke test or GitHub release fails. Neither the build nor validation jobs
have permission to publish.

## Tests

```bash
cargo test -p rnl-runtime-wasm
node bindings/runtime-wasm/build.mjs --features test-panic --out target/wasm-test
node bindings/runtime-wasm/tests/core.mjs target/wasm-test
node bindings/runtime-wasm/build.mjs
cargo build -p rnl-cli
node bindings/runtime-wasm/tests/equality.mjs
node bindings/runtime-wasm/tests/equality.mjs --snapshot
```

- The Rust tests answer requests natively, builds, outline requests (the outline `rnl-view` gives, a missing include listed), requests for one file and for the symbols of a file (what `rnl-view` gives, a file the document does not have refused), writes, replace-records requests (the included file of a subcircuit with its records replaced in its line endings, a refusal that begins with its kind, an entry that is not there, a request that is not one), catalog requests and requests for the drawings of the objects without a position (the Document of a lazy build without them, and those drawings the ones a build that carries them has, in any order, refused when the names are not the build's), the same request with the same answer every time, and call the exports as the module's caller does.
- `tests/core.mjs` tests the modules in Node: an untitled entry built from memory, a missing include listed in `Document.missing`, an error, lone surrogates, the same Document from the same request every time, a panic and running out of memory each followed by a new instance, `collect`, `collectOutline` (the files a build reads, and the levels and calls of the netlist), `collectFile` (the levels of one file, the texts of the others left out, its children and inputs, the symbol hash of the file it instantiates the one `symbols` gives, the same through the Worker), the core in a worker thread, the texts the Worker keeps (each request through it the same Document and outline as through the core, with only the texts it does not hold sent: none again, one changed, one no longer there, a lone surrogate, the files in another order), a write through the core and through the Worker, a replace-records request through the core and through the Worker (the file of the level with its records replaced, the netlist read back without errors, the refusals thrown with their kinds), the packages a build brings given to every request (in a copy of the build with a `packages.js` of its own), a drawings request through `loadCore` and through the worker thread (the Document of a lazy build, and its drawings, are the Document that carries them; a request before any lazy build, for an object that is not there and for names of another build are refused), a catalog request through `loadCore` and through the worker thread (`$RESISTOR` with its pins, box and labels, `$GROUND_SYMBOL` drawing `$GROUND`, the newest version of each name, every version, a request's own package), and `decodeText`. Without the `test-panic` feature the tests that stop the core are skipped.
- [`packages/runtime/smoke`](../../packages/runtime/smoke/README.md) installs the package into a minimal frontend built with Vite, the tarball before a publish and the version from npm after, and runs it in Chromium from the build and from the dev server.
- `tests/package.mjs DIR VERSION` checks a named build as npm gets it, before [`publish-runtime.yml`](../../.github/workflows/publish-runtime.yml) publishes it: the files `npm pack` puts into the tarball, and nothing else; the name, the version, not private, public, the license, the repository that npm's provenance checks, and exports whose files are there, the solver's among them; no code of a PNG writer in the solver's module; and no packages of the build's own.
- `tests/equality.mjs` requires that native and WebAssembly builds give identical Documents. For every file of [`tests/conformance`](../../tests/conformance/README.md)'s `cases-0.4` (`from-0.2` and `from-0.3`) and `equivalence-0.4`, every netlist of `tests/roundtrip-0.4`, the standard packages and a Latin-1 file it writes, the Document `rnl view` prints for the absolute path and the one `core.js` builds for the same entry, with the files `collect` reads from the disk as `rnl` reads them, must be deep-equal, numbers compared exactly (`Object.is`, so even 0 and -0 differ). The core builds as the web viewer asks it to, with `lazy_unplaced`, and the drawings of the objects without a position are then asked for and put in the Document, so that what is compared is what the page ends up with. `--rnl PATH` names the `rnl` command, `target/debug/rnl` by default, and `--dist DIR` the directory `build.mjs` wrote. `--view ARG` passes an argument on to `rnl view`, and `--request JSON` adds fields to every request, so that both sides get the same option: `--view --no-std --request '{"std": false}'`, or `--view --status --request '{"status": true}'`. With `--snapshot` it compares the editor interface's snapshots instead, with the host circuit and the model: the one `rnl snapshot` prints and the one the core gives for the files `collect` read, the revision included, so that the fingerprint is the same in both builds. Either way it then compares the catalog of every version of the packages the core has: the one `rnl catalog --all-versions` prints, with the arguments of `--view`, and the one the core gives for a catalog request with the fields of `--request`.

The core takes its sines, cosines and arc tangents from `libm`, a math library in Rust, so that both builds compute the same bits; the rest of its arithmetic (`+`, `-`, `*`, `/`, square roots, rounding) is correctly rounded by IEEE 754 and gives the same bits everywhere. Nothing in a Document may follow the order of a hash map, whose keys change from one build to the next, even within one instance: the corpus case `16-ties` has a hint with names equally close and several overridden statements, whose order once did, and the Rust tests and `tests/core.mjs` build it again and again. CI runs these tests in the `wasm` job of [`rust.yml`](../../.github/workflows/rust.yml).

See the [roadmap](../../docs/roadmap.md) for planned work.

### Temporary file pools

A build or snapshot request may include `pool: string[]`, the paths of explicitly included files in `files`. Pool packages are found by PACKAGE name/version before `package_dirs` and the bundled packages, even if their filenames differ. Bare include names fall back to matching pool filenames only after the including file’s relative path was tried. Merely supplying a file in `files` does not add it to the pool. A frontend gives its PATH folders as `package_dirs` and `search_paths`, and their files in `files` but not in `pool`: the pool is searched first, every file of it alike, and a PATH folder only by the order above, so that a package named by its file name in a later folder does not come before the packages of an earlier one, and a bare include is not taken from a version folder. The desktop viewer and the CLI search the same way. `collect` still requests a missing relative file and rebuilds if it becomes available, so a pool fallback never displaces a relative include that the frontend can read.

## Upgrading after 0.1.0-preview.13

Only the standard series 0.4, including the Chinese alias package `alias-zh`, remains built into the default core.
`analog-canvas-extensions` 0.1 is available through the [public catalog](https://rich-netlist.github.io/rnl-packages/catalog.json). The next npm version after preview.14 removes its optional data file and export; already published preview.14 remains unchanged. Analog Canvas and other frontends that export its USE-PACKAGE record
must download and verify that file using the catalog SHA-256, put its text into the request's `files`, and add its path to `pool` for every
build/snapshot/rebuild. The package name, version and exported netlist records stay unchanged.
See the [runtime's optional-package example](../../packages/runtime/README.md#optional-canvas-package).
An application that deliberately builds with `--packages DIR` can still opt into its own packages.
No npm version is published by this change.

In viewers, include the package in Library; the web viewer offers the public package directly below
the missing-package error when the exact version is published. In the CLI, use
`python scripts/packages.py download`, then
`rnl check file.sp --path .rnl-packages/analog-canvas-extensions/0.1`.

Viewer library indexing is opt-in. `core.library({library: {reload: false}, pool: [...paths], files: {...}})` eagerly indexes new files and returns read errors; `reload: true` rebuilds all entries. Builds accept `auto_include: true` with the same pool and files. When Auto Include finds a subcircuit that the netlist does not define in more than one Library file, it includes none and warns `Auto Include: subcircuit cell is defined 2 times in the Library (a.inc:1, b.inc:1); enter the instance to choose one, or add an explicit include`; each instance of it in the Document's `Level.children` has `candidates`, the definitions in the Library's order, each `{path, file, source, line}`: the Library file that would be included, the file that defines it, that file as shown, and the line. A viewer offers them when the instance is entered.

A build request may give `bind: {subckt, params}`, values as text for a subcircuit's parameters: only the Document's lists of parameters change (`Level.params`, `Child.params`, `Child.effective`); see [the parameters of subcircuits](../../crates/rnl-view/README.md#the-parameters-of-subcircuits). The browser's `library_prefix` maps canonical indexed paths into its isolated pool namespace; `library_edits` supplies canonical applied-text overrides. No switch changes ordinary builds or CLI parsing. Library updates preserve the last lazy drawing buffer.
