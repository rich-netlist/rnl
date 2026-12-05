# rnl-solve

A document solved: its levels read, each solved and its record written back, and the preview a viewer shows before anything is written. The `rnl` command ([`rnl-cli`](../rnl-cli/README.md)), the desktop app, the local program and the WebAssembly solver ([`bindings/solver-wasm`](../../bindings/solver-wasm/README.md)) run it. It is not the solver: that is [`rnl-solver`](../rnl-solver/README.md), with its input and output in `rnl-solver-io` and its own command in `rnl-solver-cli`. The documents are read by [`rnl-view`](../rnl-view/README.md), and the files on disk are [`rnl-files`](../rnl-files/README.md).

- `solve`: each level of a document read, handed to a solver, and its record written back, with its junction dots placed (`junction_completion`, `junction_completion_driver`, `junction_completion_problem`) and the check that the record reads back as it was solved. What `rnl solve` does; [`rnl-cli`](../rnl-cli/README.md) describes it.
- `preview`: a solve held in memory and drawn as a Document, with a report of what became of each fact, as the viewers' Solve shows it before anything is written (decision 0010).
- `respace`: each level as the record of the solver last drew it, spaced again to the spacing of its settings.
- `progress`: the progress of a solve as events; `profile`: snapshots of what the solver observed.
- `replace`: the records of one level replaced by the records it is given, in the file that holds the level (`rnl replace-records`).
- `problem`: the solver's view of each level as JSON; `solver_table`: the solver's settings as the viewers list them.
- `external_solver`: a solver program run over the [solver protocol](../../docs/solver-protocol.md) (not in WebAssembly).
- `read_host`, `interpret_file`, `interpret_file_with`: a file read and interpreted with the bundled packages; `CORE_VERSION` and `BUILD_COMMIT`, which the command and the apps show.

`rnl-cli` gives all of these under its own name too (`rnl_cli::solve`, `rnl_cli::preview`, …), as it did before they moved here.

```bash
cargo test -p rnl-solve
```
