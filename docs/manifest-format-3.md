# RNL Manifest Format 3

**Format 3 is the recommended output for new exporters.** This document specifies
the UTF-8 JSON exchanged by tools targeting Core and Viewer 0.7.0. The manifest
version is independent of the RNL language version in a netlist. See
[ADR 0021](decisions/0021-format3-unified-library.md) for the design.

Format 3 describes one scope of logical files, their sources and the rules for reading them.
Use it for a local PDK, a distributed library, a session overlay, a single-scope offline
project, a CLI build or an embedded or panel snapshot. Start with the
[working examples](#examples) or the [Format 2 migration guide](#migrating-from-format-2).

Lossless adapters keep Format 1 projects and external file lists and Format 2 unit
libraries readable. **Format 2 is deprecated for new output.** Existing
producers can migrate incrementally. No removal date is specified. Preserve legacy
behavior when reading old data, especially Format 1 integrity checks and Format 2
unit-wide bindings.

[Fields](#top-level-fields) · [Files](#file-entries-and-sources) · [Resolution](#resolution) ·
[Validation and patches](#validation-and-patches) · [Trust](#trust-and-network-access) ·
[Host profiles](#packaging-and-host-profiles)

## Identification and notation

A conforming producer must emit a valid base or a patch that validates against
its intended base. A reader must validate the resulting scope before exposing it.
A host may impose stricter resource limits or deny access. It must preserve the
origin of each resource even when it supports only a subset of the host profiles.

Use a descriptive `*.rnl.json` name such as `analog.rnl.json`. The root manifest of a project ZIP
must be named `rnl-project.json`. Detection uses content. A folder picker may first
restrict candidates to JSON files.

- Read a JSON object, optionally preceded by a UTF-8 BOM. The discriminator is the
  integer `format`. Version 3 needs no other discriminator, even for a patch.
- The common detector recognizes Format 1 with a `files` array and Format 2 with a
  `units` object. The Viewer library-file probe recognizes 2 and 3, leaving legacy
  projects to the project reader. Reject unsupported versions.
- Browser **Open File**, drag and drop, and folder discovery also look for
  a `files` object. Include `"files": {}` in configuration-only or rules-only
  patches so these entry points recognize them.
- Field names are case-sensitive. Emit unique object keys. Unless stated otherwise,
  omitted optional lists and maps are empty, omitted scalars are unset and `null`
  is not a substitute for omission. Arrays of names or logical paths contain nonempty,
  distinct strings. Keep array order.
- The [input reader](../crates/rnl-manifest/src/validate.rs) extracts recognized fields.
  It does not generally reject unknown properties or guarantee they survive a round
  trip. A misspelling may silently do nothing. Recognized fields are type-checked
  subject to the metadata and display rules below.
- The canonical model returned by the engine uses snake_case and tagged variants.
  Do not write that model directly as a manifest. In particular, `trust`,
  `anchored_source`, `compat`, `origin_unit_id` and rule tags such as `kind: "direct"`
  are not instructions for the input reader.

## Top-level fields

| JSON field | Type and default | Meaning |
| --- | --- | --- |
| `format` | integer, required | Exactly `3`, including on each patch. |
| `kind` | `"library"` or `"session"`, default `"session"` | Viewer mount and configuration lifetime, described below. |
| `id` | optional string | 1–64 ASCII letters, digits, `_`, `-` or `.`, except `.` and `..`. A display or identification hint. Never use it for uniqueness, access control or cache identity. |
| `name` | optional localized text | Human-readable name. `title` is accepted only as a fallback when `name` is absent. |
| `meta` | object | Descriptive metadata. |
| `entries` | logical path array | Selectable build roots. The first is the CLI default. May be empty, for example for a package catalog. |
| `order` | optional logical path array | Display order only. Show listed files that exist, then remaining files in map order. Use an explicit order for numeric keys. |
| `pool` | logical path array | Ordered file search pool. No implicit membership just because a file is listed. |
| `paths` | search path array | Shared search directories. |
| `leaves` | name array | Suppress automatic lookup of these otherwise undefined subcircuits. |
| `redirects` | redirect table | Shared include, package and subcircuit rules. |
| `files` | object keyed by logical path | Each value is a file object. An empty object as a value selects the implicit source. |
| `config` | object | Initial view, build settings and display preferences. |
| `base` | **no Format 3 field** | The Format 1 URL base has no effect here. The host supplies the directory, manifest URL, archive or inline context separately for each input. |

### Scope and identity

A `library` gets an isolated mount. Its files, redirects, paths and leaves belong to
that library. The Viewer can offer an entry chooser, apply the initial location and
ask once about display settings. Accepted display settings follow the mount, are
restored on leaving it and reapplied on return. Build options are scoped to the mount.

A standalone `session` manifest merges into the current session layer. Opening a
[`session` project ZIP](#offline-zip) **replaces** that layer and its overrides.
Independently mounted libraries and their overrides survive. Initial build choices,
navigation and display are one-shot. The Viewer consumes this configuration on opening,
including when display changes are declined. File and rule changes remain.

**Dissolve** can move a library into the session with logical path remapping and
collision handling. It preserves physical sources, trust and netlist text.
CLI inputs form one ordered chain of manifests in a single scope.

Keep three keys separate when implementing a host.

| Identity | Key | Used for |
| --- | --- | --- |
| Logical | `(mountId, logicalPath)`, mount ID assigned by the host | Tree, rule references, navigation and breadcrumbs. Logical paths compare exactly on every platform. |
| Physical | `PhysicalKey` of the anchored resource | Shared edit buffers, encodings, saves, watches and byte caches. Apply filesystem case rules only to local paths. Retain URL spelling, archive slot plus member name, or inline content identity. |
| Build | `(mountId, entry, unitContext, effectiveRulesVersion)` | Readings, bindings, outlines and solves. Invalidate when effective rules change. Keep unsaved edits local to their reading. |

### Names, metadata and config

Localized text is a string or an object mapping language keys to strings. Use BCP 47
tags or short language codes and supply an `en` fallback. Keys are not syntax-validated
as tags. The Viewer tries the UI locale and language variants, then English and the
first nonempty translation.

`meta.description` is localized text. `meta.license` is a string. `meta.author` accepts
JSON, typically a name, an object with a name and URL, or an array. `meta.source` is an
object, typically with `repo`, `commit` and `url`. Non-object sources are ignored.
The reader filters invalid or non-HTTPS `url` links on author and source objects.
The same four keys are accepted at the top level as fallbacks, individually overridden
by `meta`. Metadata grants no read permission.

| Field inside `config` | Input | Behavior |
| --- | --- | --- |
| `file` | logical path | Initial navigation target in the full Viewer. The CLI still builds the selected entry. |
| `level` | string | Initial level title, including `"(top)"` for the top circuit. |
| `autoInclude` | boolean | Enable automatic subcircuit lookup. |
| `includeStd` | boolean | Request the implicit standard package according to the language rules. |
| `display` | object | Proposed display preferences. |

With `file` alone, the full Viewer navigates within the current document if possible.
If the declared file is absent from that document and access is allowed, the Viewer
opens it as another entry. With `level` set, `file` qualifies the level lookup.
Embed uses only `level` for initial navigation and ignores `config.file`.

Omit switches to inherit host defaults. The Viewer starts with both enabled
unless the user changes their preferences. The engine returns `auto_include` and
`include_std`. These spellings are **not input aliases**. `display_ignored` is a
result list of unrecognized or invalid display keys. The reader computes it.

- `view` accepts `{ "fit": true }` or `{ "center": [x, y], "scale": s }` with two
  finite coordinates and finite positive scale. Fit takes precedence.
- `background` accepts `"light"` or `"dark"`. `grid` accepts `"none"`, `"dots"` or
  `"lines"`. `colors` maps names to `#RRGGBB` strings.
- Boolean keys are `names`, `roles`, `usages`, `currents`, `origins`, `flylines`,
  `net-labels`, `layout`, `skeleton-parts` and `skeleton-wires`.
- Invalid known settings are skipped and reported. Valid colors survive invalid
  siblings. Unknown display keys are preserved and reported for forward compatibility.

## File entries and sources

A logical path is a nonempty, relative, slash-separated name. Reject a leading slash,
a backslash, an empty segment, `.` or `..` segments and a leading drive or URI scheme
prefix. Do not silently resolve dot segments. Logical names may contain hidden segments,
but local source checks are stricter. Avoid names differing only by case for portability.
The parser does not impose a blanket case-insensitive collision check. For example,
`cells/A.sp` and `cells/a.sp` are distinct logical keys but can designate one
physical file on a case-insensitive disk.

| Field in `files[logicalPath]` | Type | Meaning |
| --- | --- | --- |
| `src` | string | Physical location relative to the declaring manifest, or an absolute HTTPS URL where permitted. Absolute filesystem paths and drive paths are invalid. |
| `member` | logical path | Member in the current ZIP. An accompanying HTTPS `src` records provenance only. |
| `text` | string | Inline file contents, including line endings. Mutually exclusive with both `src` and `member`. |
| `baseDir` | string | Override the directory for relative includes and relative `path=` in `@USE-PACKAGE` and `@USE-ALIASES`. Canonical output uses `base_dir`. |
| `sha256` | string | SHA-256 of the original bytes, exactly 64 hexadecimal digits, normalized to lowercase. |
| `size` | unsigned 64-bit integer | Exact original byte count. Supply both integrity fields for portable distribution. |
| `format` | nonempty string | Parser for this file only. Current names are `spice`, `spectre`, `rnl` and `text`. The manifest reader accepts a name, the build checks support. Omission selects detection. |
| `definitions` | name array | Direct subcircuit hints. Omitted means unindexed, `[]` declares none. Read text supersedes hints. |
| `label` | string | Display label for this file or entry. |
| `symbol` | logical path | Default symbol package for subcircuit bindings targeting this file. Declare the package in `files`. |
| `paths` | search path array | Search directories specific to this referring file. |
| `redirects` | redirect table | Rules specific to this referring file. |

Source selection depends on the **declaring input**, including when applying a patch.

- For local files, an omitted source uses the logical path under the manifest directory.
  Explicit relative `src` may have leading `./` and leading parent segments followed by
  a real name, for example `../shared/amp.sp`. Reject internal parent steps, hidden
  components, empty components and absolute paths. Host permissions still apply.
- For a remote manifest, an implicit or relative source resolves under the URL's directory.
  A relative name cannot traverse parents. An explicit HTTPS URL may name another
  origin, subject to the host's network policy. Remote manifests cannot supply `text`.
- Portable [project ZIPs](#offline-zip) must specify `member` on every file.
  The Rust reader also accepts the logical path as an implicit member or a relative
  `src` alone as a member name. An absolute URL alone cannot supply archived bytes.
- An inline message has no directory. Supply `text` or a permitted absolute HTTPS
  `src` for each file. Local user and agent inputs can also carry `text`.

Keep the logical directory for references distinct from the physical source directory.
When a physical locator and the logical layout differ, declare dependencies explicitly
and use `baseDir` or redirects to remove ambiguity. A nonempty `baseDir` is anchored
as a local relative directory for local inputs, otherwise as a logical directory.
Do not use a physical filename as a redirect target.

In the Rust reader, `"baseDir": ""` selects the declaring root. For local inputs
this resolves to the manifest directory. For remote, archive and inline inputs
the canonical value stays empty and the current Viewer omits it from the build
request. An include of `dep.sp` from `tb/top.sp` may then look in `tb/` instead
of the root. For portable output use a nonempty directory or an explicit redirect.

## Resolution

### Search paths and the pool

Each `paths` item is a directory string or an object with these fields.

| Key | Type | Default |
| --- | --- | --- |
| `path` | required directory string | No default. Anchor at the declaring manifest, independently of the referring file's `baseDir`. |
| `subfolders` | boolean | `false`. Enable recursive search with `true`. Package lookup also recognizes version directories. |
| `for` | nonempty array drawn from `"include"`, `"package"`, `"autoInclude"` | All three. Order within this set has no meaning. |

The string form selects both defaults. The reader deduplicates and sorts the usage
set. Use relative directory names. Local directory
syntax follows local `src`. Restricted origins use logical directories, with no parent
or absolute paths. A directory name in a manifest never authorizes enumeration on
its own.

1. For an include, try an applicable redirect first. Otherwise resolve relative to
   the referring file's effective directory. Only a **bare filename** falls back to
   directory search. An include with directory components stays relative.
2. Search eligible file-level `paths` first, then `pool` in order, scope-level
   `paths` and finally permitted global search paths. The pool contributes individual files.
   Ordinary package lookup follows the same tiers, filtering pool and directory
   candidates by the `.rnl` suffix and preferring `NAME.rnl` within a group.
   Without a requested version, the newest readable version across candidates wins.
   Pool order cannot override a newer readable version. A netlist include of a
   package raises `RNL9202`.
3. For Auto Include, explicit bindings and definitions already in the design take
   precedence. Leave an unresolved master in `leaves` external. Otherwise, when enabled,
   consider the referring file's Auto Include paths first. The shared tier includes
   pool files, catalog hints and scope Auto Include paths. The CLI searches eligible
   global candidates in a separate last tier. The Viewer appends eligible global
   paths to `scope_paths`, so their definitions compete in the shared tier.
   Multiple matches in the first applicable tier can be ambiguous even in an
   ordered pool.

**Declare accurate `definitions` for remote files that Auto Include must find.**
The CLI skips uncached remote files when building the index, even if they are
listed in `pool`. It can discover a name from a hint before fetching the selected
file. List all dependencies and use an explicit binding for competing versions.

### Redirect tables

The same object shape is used at `redirects` and `files[path].redirects`. Its optional
maps are `include`, `package` and `subckt`. Keys are nonempty. Each target refers to
a declared logical file in the same scope. Use **`to`** for the destination. The reader has no `target` alias.

Check a host's per-file session override, then the referring file's matching rule,
then the shared rule. An adapted Format 2 unit's `uses` applies between file and
shared subcircuit rules. Match inside each tier before continuing. A matching
redirect selects a destination in one step. Do not follow a chain of redirect keys
for the same operation. Further references in the destination have their own context.

| Map | Key | Input value |
| --- | --- | --- |
| `include` | Include spelling after trimming, stripping matching outer quotes and changing backslashes to slashes | Path string, `{ "to": "models.lib", "section": "tt" }`, or `{ "sections": { "fast": { "to": "models.lib", "section": "ff" }, "*": "fallback.lib" } }`. |
| `package` | Package or alias package name | Path string, `{ "to": "p.rnl" }`, or `{ "versions": { "1.0": "old.rnl", "*": "p.rnl" } }`. Version targets are strings. |
| `subckt` | Master name as called | Path string, a target object, or a nonempty ordered array of strings or target objects. A one-element array is equivalent to one target. |

- Avoid leading `./` in both the netlist include and the redirect key. Rust keeps
  the prefix while the Viewer strips every leading `./` from the key when building
  the request. For example, use `.include "models.lib"` with key `models.lib`.
  Writing `./models.lib` in both places can match in the CLI but miss in the Viewer.
- `sections` and `versions` must be nonempty maps with nonempty keys. Do not combine
  either map with a direct `to`. An exact section or version wins over `"*"`. With
  no requested section or version, only the wildcard in a map matches. A missing
  match permits the next tier.
- An include path string or an object omitting `section` retains the original
  section. Explicit `"section": null` removes it. A nonempty string replaces it.
  The reader applies the resulting section when reading the destination file.
- Package rules apply to `@USE-PACKAGE` and `@USE-ALIASES`. An inline body wins.
  A matching redirect takes priority over an explicit package path and ordinary
  search. A failed redirected load is an error with no fallback.
- A subcircuit target has required `to` and optional `definition` (nonempty string),
  `symbol` (logical package path) and `label` (string). An explicit definition can
  bind an alias. Otherwise use the target's sole declared definition if there is
  exactly one, then fall back to the called master name. The definition must be
  in the target file itself. A definition in an included file alone is insufficient.
- A target `symbol` overrides the file default and belongs to the resolved binding.
  Distinct files can use different symbols for the same master without sharing a
  global symbol assignment. The Rust resolver can inherit the file's `label`.
  The Viewer forwards only each candidate's own `label` and its picker falls back
  to `definition`. Give each variant an explicit `label`.
- The **first candidate** (index 0) supplies the parent interface. Other candidates
  remain ordered choices for navigation. A broken primary fails without automatic fallback.
  Reading the parent needs only the selected interface of an instantiated binding.
  Other operations such as bundling a complete offline project may still need
  every candidate. Keep pin order and interface compatible across variants.
- Master lookup prefers exact keys. SPICE ignores ASCII case. Spectre is
  case-sensitive by default and can switch with `insensitive=yes`. The Viewer
  deduplicates binding keys by lowercased master within each referring scope,
  so a second rule differing only in case can disappear even for Spectre.
  Avoid case-only aliases. Keep file paths, package names and section keys exact.

## Validation and patches

### What validation establishes

The [manifest engine](../crates/rnl-manifest/src/lib.rs) performs no file or network
I/O. A valid manifest does not prove that a resource exists, that its bytes match a
digest or that a netlist implements its declared interface.

- Check `entries`, `pool`, `config.file`, every `symbol` and all redirect targets
  against the resulting `files` map. A target's explicit `definition` must occur
  in its destination's `definitions` when that list is present. Display-only
  `order` can reference missing files. Duplicate names within a name or path list
  are invalid.
- Reject repeated member identities within one archive. Distinct archives may
  use the same member name. Keep paths distinct on the target filesystem as well.
- Reject cycles, including self-edges, in the graph of **file-level** subcircuit
  redirects and retained Format 2 `uses` edges. Every candidate contributes an
  edge. Shared rules do not create an edge from every file. Include recursion
  is checked while reading the selected files. The JSON validator does not
  statically expand every possible include or package lookup.
- Default limits are 50,000 declared files and 200,000 redirect keys across the
  scope and all files. A key with a candidate array, sections or versions counts
  once. The WASM manifest interface and native file probe use a 256 MiB manifest
  limit. Host transport and archive limits can be smaller.

The error kinds are `invalid-json`, `unsupported-format`, `schema`, `path`, `url`,
`trust-violation`, `limit`, `reference`, `cycle` and `conflict`. The engine supplies
a message and, when available, a file. The JavaScript functions throw `ManifestError`.
Useful [CLI and runtime diagnostics](../crates/rnl-runtime/data/diagnostics.json) include the following.

| Code | Meaning |
| --- | --- |
| `RNL8000` | Cannot read a resource, including a failed or missing download. |
| `RNL8011` | Invalid command option combination, including both network switches. |
| `RNL8043` | Invalid manifest, archive or entry selection. |
| `RNL8044` / `RNL8045` | Network denied / explicitly offline. |
| `RNL8046` | Integrity mismatch. |
| `RNL8047` | Unsafe or unsupported in-place output. |
| `RNL8701` / `RNL8702` | Ambiguous Auto Include / conflicting additional definition. |
| `RNL8720` / `RNL8721` / `RNL8722` | Binding shadows a definition / binding symbol issue / conflicting file-specific Auto Include paths. |
| `RNL9203` / `RNL9204` | Package redirected (hint) / redirected package failed. |
| `RNL9205` | Conflicting content for the same package name and version in one build. |

### Six steps for each patch

Start with a validated Format 1, 2 or 3 base. Every subsequent input in the same
chain must be Format 3. A patch can depend on the base and need not be useful alone.
The [merge implementation](../crates/rnl-manifest/src/merge.rs) applies these rules.

1. Parse with field presence intact. Distinguish omitted keys, explicit `null`
   and empty lists.
2. Anchor new sources and directories to the input that declares them, using
   that input's origin. Keep all unaffected anchors.
3. Apply the field operations below to a private copy.
4. Supply normal defaults for newly created entries. A new file follows the
   file schema, not the nullable update rules for an existing file.
5. Validate the whole result, including references, legacy bindings, cycles,
   source permissions and limits.
6. Commit only a valid result. On failure keep the preceding scope unchanged.
   Each intermediate result must validate, so remove a reference and its target
   together when necessary.

| Patch field | Operation when present |
| --- | --- |
| `kind`, `id`, `name` | Replace. `id` and `name` can be cleared with `null`. `title` is a fallback for `name`. |
| `meta` | Replace supplied metadata fields individually. Do not use `null` as a general metadata deletion operator. |
| `entries`, `order` | Replace the entire list. `[]` empties it. `order: null` removes the display override. |
| `leaves` | Append previously unseen names. `[]` adds nothing. |
| `pool`, `paths` and file `paths` | Prepend the patch list, retaining the first occurrence. An empty list clears the list. Path identity uses the anchored directory, recursion flag and usage set. |
| `files[path]` | `null` deletes the entry. An object adds or updates it. Omission leaves it unchanged. |
| File `src`, `member` or `text` | Supplying any source field replaces the whole source and its trust, even for the same spelling. Clear old `sha256`, `size`, `definitions` and `baseDir` together, then apply any replacements in this patch. |
| File `sha256`, `size`, `format`, `definitions`, `symbol`, `label`, `baseDir` | Replace individually, or clear with `null`. Unmentioned fields survive except for the source reset above. |
| `redirects` | On a file or scope, `null` clears the table, a null category clears its map and a null map value removes that key. A subcircuit array replaces the entire previous choice. |
| `sections`, `versions` | When updating a map of the same kind, merge individual keys. A null map value removes the corresponding branch. Removing the last branch drops the rule. Otherwise supply a complete replacement rule. |
| `config` | `null` resets it. `file`, `level`, `autoInclude` and `includeStd` replace or clear individually. `display` merges by top-level display key, not recursively. `display: null` clears display and its ignored-key list. |

An adapted Format 2 base retains its unit table and validates surviving bindings.
After a patch a Format 1 base uses native merge semantics. Its original files still
require eager verification in the CLI.

## Trust and network access

The host assigns a `TrustOrigin` to each input. Each file and search
directory retains the origin of the input that supplied it. Follow that origin
when resolving the next reference, including after merging a session, dissolving
a library or moving between windows. A new locator is anchored under its own
declaring input. Neither an `id` collision nor a logical rename grants access.

| Engine trust | Allowed resource context |
| --- | --- |
| `local-user` | User-selected local resources subject to native permissions, inline text, permitted HTTPS. |
| `local-agent` | Local resources confined to authorized inputs and roots, inline text, permitted HTTPS. A manifest cannot grant itself additional roots. |
| `remote` | Remote URL base and permitted HTTPS resources. No inline file text, local files, local PATH probing or borrowing another input's disk permissions. |
| `offline-archive` | Members of the assigned archive. No network fallback, inline source or global PATH. |
| `embed-inline`, `panel-snapshot` | No local directory. The engine permits inline text and HTTPS locators. The actual panel receives a bounded snapshot. |
| `builtin` | Host-supplied, read-only built-ins. Not selectable by input JSON. |

The origin of a manifest and the location of an individual resource are distinct.
For example, a local manifest can list a remote file without enabling network access.
Authorization, fetching and verification are host responsibilities.

### Native network policy

The [native fetcher](../crates/rnl-net/src/lib.rs) defaults to disabled. Use absolute
HTTPS URLs without credentials, spaces or control characters, with a nonempty host
and an optional numeric port in 1–65535. Development-only loopback HTTP exceptions
require explicit host support and are outside the portable format.

- Default limits are six concurrent requests, 32 MiB per resource, 128 MiB in flight
  and a separate 128 MiB cumulative budget per fetcher. Default connect, read and
  total timeouts are 10, 20 and 30 seconds.
- The fetcher checks resolved addresses before connecting to a verified address.
  The normal policy blocks private, loopback, link-local and other reserved ranges,
  including mapped IPv4 addresses. TLS certificate verification still uses the
  requested host. The CLI supports additional PEM roots via `SSL_CERT_FILE`.
- Redirects are disabled by default. A host explicitly enabling them must validate
  each hop, prohibit HTTPS downgrades and respect the hard cap of five hops.
  The CLI does not follow redirects.
- Only identity and gzip content encodings are supported. Enforce the decoded
  byte limit while reading. Check supplied size and SHA-256 against the resource
  bytes after transport decoding and before text decoding. Do not use bytes that
  fail integrity checks. Format 3 can defer reads until needed.

Desktop and Local start with network access off. A foreground request can offer
**Stay offline**, **Allow for this session** (current window) or **Always allow**
(the persistent network setting). The native host mediates access. A manifest
cannot enable the setting or broaden the WebView content security policy. Web
hosts instead use browser fetch and are subject to browser policy and CORS.
Do not assume native fetcher limits or redirect behavior in a browser.

## Packaging and host profiles

### Offline ZIP

Package a **single scope**. Put a UTF-8 `rnl-project.json` at the archive root.
For portable output every file must have a distinct, explicit `member`. Omit
`src` or supply an HTTPS provenance URL. When opening a `session` archive, the
Web Viewer adds missing `member` fields and retains any relative `src`. That
combination fails validation when the Viewer merges the new session layer.

Include both `sha256` and `size` on every file for a verifiable offline export.
Hash the uncompressed member bytes exactly, including any BOM and line endings.
Include all selected entries and transitive dependencies, including symbols, packages
and alternate targets needed offline. Preserve logical references when renaming ZIP
members. Never rely on a recorded origin URL to repair a missing member.

The native CLI reads ZIP32 stored or deflated members and verifies CRC-32. It
rejects a colon (`:`) or NUL anywhere in a member name. Encode non-ASCII names
as UTF-8 and set ZIP general-purpose flag bit 11. The Viewer otherwise decodes
names as Latin-1. Avoid encryption, ZIP64, duplicate names and unsafe member paths.
The CLI allows 5,000 project files and 1 GiB of expanded project data, excluding
the root manifest and directory entries. Each member including the manifest is
limited to 256 MiB expanded. The local archive input ceiling adds 256 MiB for
the manifest and 64 MiB for overhead
to the 1 GiB budget. The Web Viewer has a 256 MiB project budget. The Viewer
checks every listed member before mounting the project. Test the resulting ZIP offline.

Opening a `session` ZIP (the default kind) clears the previous session and its
overrides before loading the project. If the session merge fails, the Viewer
restores the previous state. Independent mounts and their overrides remain intact.
A `library` ZIP opens as a separate mount. Web keeps archive bytes in memory.
Desktop and Local extract editable copies to the chosen directory. They set
`src` to each extracted file's relative path and remove `member`, `sha256` and
`size` from the local manifest. The original ZIP stays unchanged.

### CLI

Run these commands in the [example directory](#examples). Use new output directories.

```sh
rnl check --manifest analog.rnl.json --offline
rnl check --manifest analog.rnl.json --manifest session.rnl.json --entry tb/top.sp
rnl render --manifest analog.rnl.json --entry tb/top.sp --flylines -o drawings
rnl solve --manifest demo.zip -o solved
```

For a published manifest, substitute its HTTPS URL in
`rnl check --manifest https://example.org/analog.rnl.json --allow-network`.
Without authorization remote reads fail. `--offline` explicitly forbids them.
An offline policy takes precedence over any permission to fetch.
The CLI rejects combining `--offline` and `--allow-network`. Use one or neither.
A remote input is JSON. Supply a local file for a project ZIP.

- `--manifest` is repeatable and incompatible with `--request`. It works with
  `check`, `dump`, `view`, `explain`, `groups`, `snapshot`, `render`, `problem`,
  `solve`, `preview`, `comments` and `catalog`.
- Select an entry with `--entry` or, on commands accepting it, positional `FILE`.
  The two are mutually exclusive. A normalized logical path among `files` wins
  over a legacy Format 2 unit ID of the same name. With neither selector the
  default build root is `entries[0]`. A build without a selector or default fails.
  A package-only `catalog` can omit the entry. `config.file` and `config.level`
  never change the build root.
- Entry format priority is `--format PATH=NAME`, `--dialect`, file `format`,
  then detection. Each included file has its own format. A manifest `"format": "rnl"`
  selects a parser only. CLI `--format PATH=rnl` additionally registers a package
  ahead of normal search. `--path` adds global search directories and
  `--package-dir` adds package-only directories.
- Auto Include defaults off in the CLI. Explicit `--include-std` or `--no-std`
  takes precedence over `config.includeStd`. Use `--confine` to restrict local
  reads for `check`, `dump`, `view` and `preview`. For remote, archived or shared
  inputs use `solve -o DIR`. In-place output requires eligible, unshared local files.

See the [CLI reference](../crates/rnl-cli/README.md) for output and companion file rules.

### Viewer, agent and panel

A mounted library can present its entries for selection. With no entries the
Viewer can offer listed files. Export an explicit list to avoid host-dependent
fallback. A local library selected by a person goes through the host's file and
directory permission checks. Do not assume that the entire manifest directory
or an arbitrary parent becomes readable.

Local's repeatable `--manifest PATH` authorizes declared local resources at startup.
Use `rnl-viewer-local --panel-push --manifest analog.rnl.json --entry tb/top.sp`
for a supported local snapshot. The panel receives logical names and supplied
contents, without a disk reader. Snapshot collection starts from the chosen entry,
pool and rule targets and can be partial. Supply a locally available entry.
A panel push is not a remote library download.

### Web Embed

For a URL source, set the iframe query to
`?embed=1&manifest=https%3A%2F%2Fexample.org%2Fanalog.rnl.json&entry=tb%2Ftop.sp`.
URL-encode parameter values. Serve the manifest and its dependencies with appropriate
CORS headers. Specify a host origin with the `origin` query parameter.

For an inline source, set `embed=1` and `origin` to the embedding page's exact
origin. After the Viewer sends `ready`, send an `open` message. The following
example assumes `frame` is the iframe element. Register the listener before
loading it. Replace the example origin with the Viewer's actual origin.

```js
const viewerOrigin = "https://viewer.example.org";
window.addEventListener("message", (event) => {
  if (event.origin !== viewerOrigin || event.source !== frame.contentWindow) return;
  if (event.data?.rnl !== 1 || event.data.type !== "ready") return;
  frame.contentWindow.postMessage({
    rnl: 1, type: "open", requestId: "demo-1", entry: "main.sp",
    manifest: {
      format: 3, entries: ["main.sp"],
      files: { "main.sp": { text: "* demo\nR1 a 0 1k\n.end\n" } }
    }
  }, viewerOrigin);
});
```

The entire `open` message must fit in 64 MiB after JSON serialization and UTF-8
encoding. Optional `entry` and `level` strings must each contain a non-whitespace
character and fit in 1,024 UTF-16 code units before trimming. Handle `loaded` or
`error` with the same `requestId`. An optional request ID is a nonempty string
of at most 128 UTF-16 code units. Supply either `manifest` or `url`.
For `manifest` use an absolute HTTPS URL string or a plain Format 3 object, never
JSON text in a string. An object has no implicit file base. Use inline `text` or
absolute HTTPS `src`. Embed creates a read-only isolated mount without global
paths. It uses the requested entry, first listed entry or first file, in that order.
Its defaults enable Auto Include and implicit standard packages.

### Runtime integrators

Use the synchronous [runtime manifest API](../packages/runtime/README.md#unified-manifests)
after loading the core. `parseManifest` and `validateManifest` take the core, input
and host options. `mergeManifests` takes the core and an ordered array of
`{ manifest, options }` inputs. Assign `origin` separately for each input. Supply a
directory or full manifest URL as the host option `base`, or an `archiveId` for ZIP
slots. Keep original inputs for subsequent merges.

For the flat build and solve request, map parser choices to `formats` and set
`registered_packages: []` for manifest-only formats. Omitting the field retains
legacy automatic registration of explicitly marked RNL packages. Supply paths
in the list to opt in individually. Forward the same effective paths, redirects,
catalog, bindings and leaves to builds, edits and solves.

## Examples

### 1. Local library with a distributed alternative

Save as `analog.rnl.json`. The primary target is local, so the parent can be
checked offline. The alternative URL is illustrative. Replace it with a reachable
HTTPS file defining `amp_pex` before selecting that variant. To publish the whole
library, serve the JSON and local files with the same relative layout.

```json
{
  "format": 3,
  "kind": "library",
  "id": "analog",
  "name": { "en": "Amplifier examples" },
  "meta": { "description": "One interface and two implementations" },
  "entries": ["tb/top.sp", "cells/amp.sp"],
  "order": ["tb/top.sp", "cells/amp.sp", "cells/pex.sp"],
  "files": {
    "tb/top.sp": {
      "format": "spice",
      "redirects": {
        "subckt": {
          "AMP": [
            { "to": "cells/amp.sp", "definition": "amp_core", "label": "Schematic" },
            { "to": "cells/pex.sp", "definition": "amp_pex", "label": "Extracted" }
          ]
        }
      }
    },
    "cells/amp.sp": { "definitions": ["amp_core"] },
    "cells/pex.sp": {
      "src": "https://example.org/models/amp-pex.sp",
      "definitions": ["amp_pex"]
    }
  },
  "config": { "autoInclude": false, "display": { "grid": "dots" } }
}
```

Create `tb/top.sp` relative to the manifest directory. The example places the
three devices and leaves routing to the host. The render command shows flylines.

```text
* amplifier bench
* @RNL(type="header") { @VERSION("0.4") }
* @RNL { #V1 @PLACE(0, 0); #X1 @PLACE(12, 0); #R1 @PLACE(24, 0) }
V1 in 0 1
X1 in out AMP
R1 out 0 1k
.end
```

Create `cells/amp.sp` under `cells/`.

```text
* amplifier interface
.subckt amp_core in out
R2 in out 2k
.ends amp_core
```

### 2. Session overlay

Save as `session.rnl.json`. Apply it after the library in the **same CLI chain**.
It replaces the entry list and display grid, adds a label and keeps the original
source and both candidate bindings. In the Viewer, opening a session input
targets the session layer. It does not edit a separately mounted library.

```json
{
  "format": 3,
  "kind": "session",
  "entries": ["tb/top.sp"],
  "files": { "tb/top.sp": { "label": "Review bench" } },
  "config": { "includeStd": true, "display": { "grid": "lines" } }
}
```

### 3. Self-contained project ZIP

Save this as `rnl-project.json`. The only other member is `files/main.sp`.
Its exact 22 bytes are the UTF-8 encoding of `"* demo\nR1 a 0 1k\n.end\n"`
with LF line endings, one final LF and no BOM.

```json
{
  "format": 3,
  "kind": "session",
  "entries": ["main.sp"],
  "files": {
    "main.sp": {
      "member": "files/main.sp",
      "format": "spice",
      "size": 22,
      "sha256": "dabd4acaa2dd0f4b33ebccf23558d60792e57b3082919489b115cdeea7f714fe"
    }
  }
}
```

Run this Python snippet beside the saved manifest to create `demo.zip`.

```python
from zipfile import ZipFile

with ZipFile("demo.zip", "x") as project:
    project.write("rnl-project.json", "rnl-project.json")
    project.writestr("files/main.sp", b"* demo\nR1 a 0 1k\n.end\n")
```

Check with `rnl check --offline --manifest demo.zip`. The logical entry remains
`main.sp` even though the ZIP member is under `files/`.

## Migrating from Format 2

Convert `rnl.lib.json` by assigning stable logical paths before rewriting any
references. The [compatibility adapter](../crates/rnl-manifest/src/compat.rs)
is useful as a reference for the old behavior.

| Format 2 input | Format 3 output |
| --- | --- |
| `format: 2` | `format: 3` and explicit `kind: "library"`. Omitting the kind changes the scope. |
| `units[id].dir` and `entry` | A `files` key for the entry file. Use its natural path if safe and unique, otherwise allocate a stable logical alias and set `src`. For a nested entry use its actual parent for `baseDir` when needed. |
| `entries` of unit IDs | Ordered logical paths. Keep the intended default first. Do not use the old unit ID as the manifest ID to resolve references. |
| Unit `definitions` and `label` | Corresponding file fields. List accurate direct definition names. |
| Unit `uses[master]` as an ID or `{ unit, definition }` | A `redirects.subckt[master]` target using the unit's logical path in `to`. Emit `definition` explicitly for aliases and units defining multiple subcircuits. |
| Unit `symbol` | Resolve relative to the old **manifest**, declare the symbol package as a separate file and refer to its logical key. An explicit target symbol overrides the file default. |
| `searchPaths` | `paths` entries with `"for": ["include"]`. |
| `packageDirs` | `paths` entries with `"for": ["package"]`. A plain string enables all usages and may change lookup. |
| `leaves`, `title` | `leaves`, `name`. |
| Top-level `display` and `level` | `config.display` and `config.level`. If migrating a legacy project or tool-specific file selection, put its **logical path** in `config.file`. Format 2 does not define a unit selection by top-level `file`. |

**Preserve the reach of each binding.** Format 2 `uses` applies throughout a unit,
including its included files. A Format 3 file rule applies only to calls in that
file. Put a binding shared across the whole library at scope level. Otherwise
place it on every referring file that needs it. If two units share the same
included file but bind its calls differently, use separate logical views with
appropriate rules or separate mounts. A shared physical source need not imply
one build identity.

Before switching exporters, compare entry selection, direct and nested includes,
bound pins and symbols, variant navigation and solver output on representative
designs. Verify each alternate explicitly. Check an exported archive with network
access disabled and its original source tree unavailable.
