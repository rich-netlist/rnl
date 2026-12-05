# crates

The Rust workspace ([`../Cargo.toml`](../Cargo.toml)). The crates implement the RNL language standard 0.3 ([`spec/`](../spec/README.md)), and still read files of 0.2: they read a netlist and its records, report diagnostics, build the effective model, draw what has coordinates, and solve what has not ([`rnl-solver`](rnl-solver/README.md)). A file is read in the version it declares, and a main file without a header record in 0.3, the tool's default (16.1); a file that declares 0.2 reads as it did before 0.3 was read. They were written against the draft the standard was consolidated from, and the profile they support has not been checked against the published text yet (see the roadmap); section numbers in code comments and diagnostics are the standard's.

| Crate | Responsibility |
| --- | --- |
| [`rnl-runtime`](rnl-runtime/README.md) | Language core: records, names and references, effect rules, symbols, diagnostics, the effective model, and writeback. Reads no files. |
| [`rnl-host-spice`](rnl-host-spice/README.md) | Reads SPICE netlists into the runtime's host document. |
| [`rnl-host-spectre`](rnl-host-spectre/README.md) | Reads Spectre netlists, including `simulator lang=spice` parts. |
| [`rnl-render`](rnl-render/README.md) | Draws an effective model as basic primitives and SVG. |
| [`rnl-view`](rnl-view/README.md) | The core interface for frontends: a workspace in, a Document out, with the standard packages bundled; the editor interface's snapshot; and the catalog of the symbols, definitions and sets of the packages. Reads no files. |
| [`rnl-edit`](rnl-edit/README.md) | Writing RNL into host netlists: the ops of an edit transaction into a netlist without RNL, in the standard form. Reads no files. |
| [`rnl-cli`](rnl-cli/README.md) | The `rnl` command: check, render, dump, view, snapshot, catalog, problem, solve, preview, strip generated records, and write a transaction's ops. |
| [`rnl-files`](rnl-files/README.md) | The files of a document on disk, for the command and the viewers: text encodings, the `FsProvider` that reads files and package directories, the files a viewer lists, and writing a file whole or not at all. |
| [`rnl-solve`](rnl-solve/README.md) | A document solved: its levels read, each solved and its record written back with its junction dots and the check that it reads back, and the preview a viewer shows before anything is written. The command, the desktop app, the local program and the WebAssembly solver run it. Not the solver itself, which is `rnl-solver`. |
| [`rnl-solver`](rnl-solver/README.md) | The solver (solver v1): the resolution of 8.5 with exact rationals, a structure-first search, coordinates by a lexicographic LP, the routing of the ROUTEs and the layered objectives; `rnl solve` writes its results back. Reads no files. |

```bash
cargo build --release -p rnl-cli
cargo test --workspace
```

The runtime, the renderer, both host adapters, `rnl-view` and `rnl-edit` build for `wasm32-unknown-unknown`, and take their sines, cosines and arc tangents from `libm`, so that native and WebAssembly builds compute the same bits. The binding in [`bindings/runtime-wasm`](../bindings/runtime-wasm/README.md) builds them into one module; CI requires that its Documents are those of the native build.

The crates are not published. See the [roadmap](../docs/roadmap.md) for planned work.
