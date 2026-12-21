# 0021 — Format 3 unified manifests, scoped libraries and controlled desktop networking

Status: accepted (targeted for core and Viewer 0.7.0).

See the [Format 3 manifest specification](../manifest-format-3.md) for the public JSON contract and examples.

## Context

Format 1 (flat file snapshots with URLs, SHA-256 checksums and project ZIP archives) and Format 2
(in-place multi-unit libraries with explicit `uses` bindings) solved orthogonal problems in separate
code paths. Neither format could express distributed online libraries (such as TOA exports) with
on-demand lazy loading, per-file include/package/subcircuit redirects, per-file search paths,
multi-version subcircuit choices, or headless CLI consumption. In addition, the Viewer split its
library sidebar across seven distinct mechanisms, and desktop builds had no user-controlled path to
fetch remote manifest resources safely.

## Decision

1. **Unified Format 3 manifest.** Format 3 becomes the single canonical manifest model for local
   libraries, distributed online URL libraries, single-scope project ZIP archives, web embeds, agent
   sidecar panels, and CLI runs. Format 1 and Format 2 remain fully supported via lossless adapters.
2. **Three orthogonal file identities.** Every host and core subsystem keeps three keys distinct:
   - *Logical file identity* `(mountId, logicalPath)` for directory trees, redirects, paths and
     breadcrumbs (`mountId` is assigned at runtime; manifest `id` is never a unique or security key).
   - *Physical resource identity* (`PhysicalKey`, normalized by host filesystem case rules for local
     disk only, never case-folded for URLs, ZIP members or virtual browser paths) for edit buffers,
     atomic saves, encodings, disk watching, companion comment files and content caching.
   - *Build identity* `(mountId, entry, unitContext, effectiveRulesVersion)` for outlines, readings,
     bindings, solves and cache invalidation.
3. **Scoped libraries vs. session layer.** A Format 3 manifest declares `"kind": "library"` or
   `"kind": "session"` (default `"session"`):
   - A `library` manifest mounts into its own isolated scope whose `paths`, `redirects` and `leaves`
     apply only to designs within that library, and whose `config.display` follows that library
     after one-time user confirmation.
   - A `session` manifest merges directly into the session layer; its `config` is offered once on
     load and discarded afterward regardless of choice.
   - Mounted libraries may be transactionally dissolved into the session layer in the Viewer GUI
     without altering physical sources, netlist text or trust boundaries.
   - Format 1 external manifests retain their existing cross-file pool search as an explicit
     Format 1 compatibility exception; native Format 3 libraries stay strictly isolated.
4. **File-local rules, multi-version subcircuits and deterministic merging.** Files carry their own
   `paths` and `redirects` (`include` with optional per-`section` map, `package` with optional
   per-`version` map, and `subckt` supporting either a single target or an ordered multi-version
   candidate array whose first entry is the deterministic parent interface while remaining
   candidates load lazily on demand). Multi-manifest merges in the same scope follow a deterministic
   six-step pipeline: presence-preserving parse, per-manifest base anchoring, per-field patch (with
   atomic replacement of `(src/member/text, sha256, size)` whenever physical source changes),
   defaulting for new entries, full reference/cycle/trust validation, and atomic commit.
5. **Single pure-Rust manifest crate (`rnl-manifest`).** Validation, Format 1/2 adaptation,
   merging, trust-origin enforcement and scope resolution live in one zero-I/O Rust crate compiled
   for native hosts (CLI, Desktop Tauri IPC, Local serve) and WebAssembly (`runtime-wasm`).
   `rnl-runtime` remains free of manifest JSON parsing and gains only dialect-neutral contextual
   resolution primitives.
6. **Origin-bound permissions and default-off network access.** Every file and search path carries
   an immutable `TrustOrigin`; remote manifests can never read local disk paths or probe local
   `PATH` directories even when loaded in `session` mode. Desktop, Local and CLI default to network
   access **off**: Desktop and Local prompt before foreground remote fetches via a Rust-side
   controlled HTTPS fetcher without loosening the Tauri WebView CSP, and CLI requires explicit
   `--allow-network` (with `--offline` taking highest precedence).

## Consequences

- `rnl` CLI can check, solve and render Format 3 designs without launching a Viewer, and all hosts
  share identical manifest semantics.
- Format 1 retains eager full-manifest SHA-256 verification and ordered `pool` semantics; Format 2
  retains unit-wide `uses` scope, safe virtual paths for leading `..` directories, true parent
  `baseDir` for nested entries, and manifest-relative `symbol` paths.
- Bound symbol resolution in `rnl-runtime` associates symbols by resolved binding identity rather
  than global master name, preventing symbol collisions across files.
- Display ordering (`files` key order, plus optional `order` for numeric keys) is strictly visual
  and never alters resolution semantics.
- VS Code host extensions remain on the existing protocol in 0.7.0 and retain backward-compatibility
  coverage; multi-library workspace ZIPs and CLI `--all-entries` are deferred.
