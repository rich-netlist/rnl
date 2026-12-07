# Fuzz targets

Fuzz targets for the readers of the RNL core, for [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz) and libFuzzer. They are run by hand, never in CI. This folder is a workspace of its own, so the repository's workspace, its `Cargo.lock` and CI do not build it.

| Target | Input | What it runs |
| --- | --- | --- |
| `spice` | a SPICE netlist with its RNL records | `rnl_view::build`, with the parts a viewer asks for |
| `spectre` | a Spectre netlist with its RNL records | the same |
| `records` | RNL statements, written into one record of a fixed SPICE netlist | the same |
| `edit` | a JSON array of ops on a fixed netlist, or a whole write request | `rnl_edit::write_diagnosed` |
| `solver_io` | a solver input, or an input, a NUL byte and the result a solver gives for it | `rnl_solver_io::parse_json`, `decode_input`, and `decode_result` against the input's problems |

The netlist targets read their entry as `/w/top.sp` or `/w/top.scs`. Beside it are files that it may include: `inc.sp`, `lib.l` (sections `tt` and `ff`), `inc.scs`, `lib.scs` (sections `tt` and `ff`) and the package `parts.rnl`.

A target fails when the code panics, overflows its stack, runs out of memory, or takes longer than the timeout. Each of these is a fault, whatever the input: the core ends any input with a result or a clear error (1.6).

## Running

cargo-fuzz needs a nightly toolchain, and libFuzzer runs on Linux and macOS (on Windows, use WSL):

```sh
rustup toolchain install nightly --profile minimal
cargo +nightly install cargo-fuzz --locked
python3 fuzz/seed.py                 # seeds from the repository's files, into fuzz/corpus/
cd fuzz
cargo +nightly fuzz run -s none records -- -max_len=65536 -timeout=20 -rss_limit_mb=2048
```

- `-s none` leaves out AddressSanitizer, the default of cargo-fuzz. The crates have no `unsafe` code for it to check, and it makes a build of a netlist that uses the standard package about 75 times slower (0.3 s becomes 23 s), so the netlist targets would only report timeouts. Debug assertions and overflow checks stay on, so an overflow is a fault.
- `-timeout=20` reports an input that takes more than 20 s.
- `-rss_limit_mb=2048` reports one that needs more than 2 GiB. The core keeps a reading under 1 GiB.
- `-max_total_time=S` stops after S seconds.
- `-jobs=N -workers=N` runs N processes.

A failing input is written to `fuzz/artifacts/<target>/`. Run it again with:

```sh
cargo +nightly fuzz run -s none records artifacts/records/crash-…
```

Reduce it with `cargo +nightly fuzz tmin -s none records artifacts/records/crash-…`.

`seed.py --rnl PATH --solver PATH` also seeds `solver_io`, with the inputs `rnl problem --solver-input` writes for the netlists of the repository, and with the results `rnl-solver` gives for them.

`fuzz/corpus/` and `fuzz/artifacts/` are not committed. A fault found goes into a test of the crate it is in, with the smallest input that shows it.
