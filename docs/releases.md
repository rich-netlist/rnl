# Release lines

| Line | Tag | Version source | GitHub latest |
| --- | --- | --- | --- |
| Core (CLI and `@rich-netlist/runtime`) | `core-vX.Y.Z` | Root `Cargo.toml`, `[workspace.package].version`; the standalone `rnl-solver-cli` has its own version | Yes, except `legacy-0.3` |
| Viewer (desktop, web, local and VS Code) | `viewer-vX.Y.Z` | `apps/desktop/Cargo.toml` and `apps/desktop/tauri.conf.json`, which must match | No |
| Language standard | `spec-X.Y-rN` | The language series and revision in `spec/` and the existing spec tag | No |

The web build reads the Viewer version from `tauri.conf.json`. The About dialogs also name
the core version and build commit. A Viewer release updates the desktop and local Viewer
versions, their lockfile entries, the VS Code extension version, and the Viewer release notes.
Use `npm --prefix apps/vscode version X.Y.Z --no-git-tag-version` to set the extension's
manifest and npm lockfile to the Viewer version. A core release updates the workspace version,
the core entries in `Cargo.lock`, `apps/desktop/Cargo.lock` and `apps/local/Cargo.lock`,
and the core notes. The npm build takes its version from the same workspace manifest.

## Rehearse before publishing

Run **Core release** (`core-release.yml`) manually on the proposed branch. It validates the
versions and `release-notes/core/X.Y.Z.md`, builds four native CLIs and the npm package, tests
each extracted CLI, smoke-tests the npm tarball with Vite, and compares the downloaded Linux
artifact with a debug CLI byte for byte for `check`, `view` and `render` over both conformance
series. The combined `rnl-core-X.Y.Z` artifact contains four archives, the npm tarball and
`SHA256SUMS.txt`. Individual platform artifacts also have checksums.

PRs and manual rehearsals build, pack and smoke-test the npm package even when that core
version is already published. The registry publication dry-run runs only for a pushed
`core-v*` tag; Viewer-only changes do not require a new core version or npm publication.

Windows x64 uses MSVC with `+crt-static` and checks DLL imports for VC++/UCRT dependencies.
Linux x86_64 uses static musl on Ubuntu 22.04 and checks ELF dependencies and interpreter.
macOS Apple Silicon and Intel each build and execute on a matching native runner. Linux
arm64 is not built in the initial matrix. CLI filenames have no version suffix, so the
latest release offers stable links such as
`https://github.com/rich-netlist/rnl/releases/latest/download/rnl-x86_64-pc-windows-msvc.zip`.
Archives contain MIT, CC0 and OFL licences and the font copyright notice.

Run **Viewer release** manually on the same branch to build the desktop and local downloads
and the universal VS Code extension. The combined artifact has sixteen downloads and
`SHA256SUMS.txt`.
Both workflows accept an optional `candidate_tag` to check a proposed tag without creating
one. For example, dispatch Core release with `core-v999.0.0` or Viewer release with
`viewer-v999.0.0`: validation fails and build jobs are skipped. Neither manual rehearsal creates
a release. Core release also runs as a PR check for relevant changes, with only the
Windows and Linux CLI builds.

Use **Core release** for the rehearsal. A successful manual **Publish runtime**
run can trigger Pages even though it skips npm publication. A push to `main`
that matches the Pages path filters can deploy the web viewer before the
downloadable releases are available.

## Publish the core, after the user's release decision

1. Confirm the version and the npm dist-tag. The user chose (2026-10-22) core 0.2.0 as the
   first core release and npm `latest`. The user chose (2026-10-23) Viewer 0.2.0 as the next
   independent Viewer release; preparing it does not publish a new core version. The user chose
   (2026-10-23) core 0.3.0 and Viewer 0.3.0, released together, with npm `latest`, and then
   Viewer 0.3.1 with the macOS packages and the Linux Chinese font fallback, keeping core 0.3.0. The user
   chose (2026-10-24) core 0.4.0 and Viewer 0.4.0, released together, with npm `latest`;
   (2026-10-25) core 0.4.1 and Viewer 0.4.1, released together, with npm `latest`;
   (2026-10-25) core 0.5.0 and Viewer 0.5.0, released together, with npm `latest`;
   (2026-10-25) core 0.5.1 alone, with npm `latest`; Viewer stays 0.5.0; and
   (2026-10-26) core 0.5.2 alone, with npm `latest`; Viewer stays 0.5.0; and
   (2026-10-27) Viewer 0.5.1 alone; core stays 0.5.2; and
   (2026-10-27) core 0.5.3 alone, with npm `latest`; Viewer stays 0.5.1; and
   (2026-10-30) Viewer 0.5.2 alone; core stays 0.5.3; and
   (2026-10-30) core 0.5.4 alone, with npm `latest`; Viewer stays 0.5.2; and
   (2026-10-31) core 0.5.5 and Viewer 0.5.3, released together, with npm `latest`; and
   (2026-11-18) core 0.5.6 alone, with npm `legacy-0.3`; Viewer stays 0.5.3; and
   (2026-11-18) core 0.5.7 alone, with npm `legacy-0.3`; Viewer stays 0.5.3; and
   (2026-11-19) core 0.6.0, the first core of the language 0.4 alone, and Viewer 0.6.0, released
   together, with npm `latest`; and
   (2026-11-20) core 0.6.1 and Viewer 0.6.1, released together, with npm `latest`; and
   (2026-11-23) core 0.6.2 and Viewer 0.6.2, released together, with npm `latest`; and
   (2026-11-26) core 0.6.3 and Viewer 0.6.3, released together, with npm `latest`; and
   (2026-12-01) core 0.6.4 and Viewer 0.6.4, released together, with npm `latest`; and
   (2026-12-02) core 0.6.5 alone, with npm `latest`; Viewer stays 0.6.4; and
   (2026-12-13) core 0.6.6 and Viewer 0.6.5, released together, with npm `latest`; and
   (2026-12-16) core 0.6.7 and Viewer 0.6.6, released together, with npm `latest`.
   (2026-12-22) core 0.7.0 and Viewer 0.7.0, released together, with npm `latest`.
   (2026-12-22) Viewer 0.7.1 alone; core stays 0.7.0.
   (2026-12-31) core 0.7.1 and Viewer 0.7.2, released together, with npm `latest`.
   (2027-01-02) core 0.7.2 and Viewer 0.7.3, released together, with npm `latest`.
2. Update the chosen core version and locks, rename/write `release-notes/core/X.Y.Z.md`, and
   set repository variable `CORE_NPM_DIST_TAG` to the agreed `next`, `latest` or `legacy-0.3`.
   Publication fails if this variable is absent or has another value. Do not infer a dist-tag
   from SemVer.
3. Review a successful rehearsal on that commit, then create and push `core-vX.Y.Z` only
   when release approval has been given. Tag and workspace version must match exactly.

A `core-v*` tag push starts `publish-runtime.yml`, which calls `core-release.yml` to build and
validate everything first. Its filename stays unchanged because npm's trusted publisher is
bound to it. After every build, test, parity check and checksum passes, it publishes the
packed npm tarball via OIDC, smoke-tests the published version, then creates **RNL core X.Y.Z**
with `--latest`, or with `--latest=false` under the dist-tag `legacy-0.3` (below). The npm
version equals the core tag's version. No `runtime-v*` tag triggers
publication anymore: historical `runtime-v0.1.0-preview.N` tags belonged to the former,
independently numbered npm previews (including preview.15). Their published packages remain
available and unchanged. A bare `npm i @rich-netlist/runtime` follows npm's `latest`
pointer. Pin an exact version for reproducible builds.

### The last core of the language 0.3: `legacy-0.3`

The user chose (2026-11-16) that the last 0.5.x core, the last that reads and writes the
language 0.3 and carries `rnl upgrade` to 0.4, is published with the npm dist-tag `legacy-0.3`,
so that `npm i @rich-netlist/runtime@legacy-0.3` keeps finding it after 0.6.0. Trusted
publishing can publish but cannot run `npm dist-tag add`, so the tag is given at publication:
set `CORE_NPM_DIST_TAG` to `legacy-0.3` before pushing that core tag, and back to `latest` for
the next core. With `legacy-0.3` npm `latest` does not move, and the GitHub Release is created
with `--latest=false`, so the release that GitHub shows as latest does not move either.

### Failure and recovery

GitHub and npm cannot commit a release atomically. Build/test/validation failures publish
neither. If npm publication fails, the GitHub release job cannot run. If the published npm
smoke test or GitHub release creation fails after npm succeeds, npm may contain the version
while GitHub has no core release; its latest pointer has not moved. An interrupted GitHub
upload may also leave a partial release: inspect its assets and checksums before treating it
as complete.

Do not republish or unpublish an existing npm version. Inspect the failed run and compare
the published package's integrity with the tested tarball; resolve the failure, rerun only
the failed smoke/release jobs with that run's retained artifacts. If a partial GitHub release
exists, repair its assets/checksums explicitly; then set it latest only if its publication
would have: a release published under `legacy-0.3` stays not latest, and the release GitHub
showed as latest before stays so. Any recovery still
needs the original release approval. A new version needs a new reviewed tag and notes.

## Other lines

RNL 0.4 revision 4 was released on 2026-12-16. Core 0.7.2 was released on 2027-01-02
and `@rich-netlist/runtime@0.7.2` on 2027-01-02 with the npm dist-tag `latest`.
Viewer 0.7.3 was released on 2027-01-02, including the universal VS Code extension.

Viewer publication retains `--latest=false` and its own release notes. Standard publication
also uses `--latest=false` with its existing `spec-*` tags and files. To download a Viewer,
select its latest `viewer-v*` release rather than the repository's latest endpoint. The
website continues to resolve Viewer downloads from those tags; CLI links use the fixed
latest endpoints.

The static local viewer for older enterprise Linux serves the web viewer on the loopback
address. `scripts/release.py` checks its Cargo manifest and lockfile against the Viewer version.
`local-linux.yml` builds three packages (plain, with public packages, and with public packages
and Mozilla's unmodified Firefox ESR). It tests the Firefox package in containers of CentOS 7,
Rocky 8 and Rocky 9. The `viewer-v*` release includes all three packages and their checksums.
Help > Check for Updates reads the `viewer-v*` tags. Release validation checks
`apps/local/ci/firefox.lock` against Mozilla's current ESR version.

The CLI is unsigned. Windows may show SmartScreen. A macOS browser download may require
`xattr -d com.apple.quarantine rnl` after verifying and extracting the archive.
