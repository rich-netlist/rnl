"""Validate release versions and VSIX contents, package the CLI, and test release builds.

Uses only Python 3.11's standard library. All builds are done by the calling workflow.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tarfile
import tempfile
import tomllib
from xml.etree import ElementTree
import zipfile

import bundle_packages
import packages

ROOT = Path(__file__).resolve().parent.parent
TARGETS = ("x86_64-pc-windows-msvc", "x86_64-unknown-linux-musl",
           "aarch64-apple-darwin", "x86_64-apple-darwin")
SEMVER = re.compile(r"(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-(?:0|[1-9]\d*|\d*[A-Za-z-][0-9A-Za-z-]*)(?:\.(?:0|[1-9]\d*|\d*[A-Za-z-][0-9A-Za-z-]*))*)?")
VSIX_MAX_BYTES = 50 * 1024 * 1024
VSCODE_LOCALES = ("", ".de", ".es", ".fr", ".ja", ".ko", ".zh-cn", ".zh-tw")


def versions(root=ROOT):
    core = tomllib.loads((root / "Cargo.toml").read_text("utf-8"))["workspace"]["package"]["version"]
    viewer = tomllib.loads((root / "apps/desktop/Cargo.toml").read_text("utf-8"))["package"]["version"]
    config = json.loads((root / "apps/desktop/tauri.conf.json").read_text("utf-8"))["version"]
    if viewer != config:
        raise ValueError(f"Viewer manifest version {viewer} differs from Tauri version {config}")
    # the local viewer for older Linux (apps/local) is released with the Viewer, at its version
    local = tomllib.loads((root / "apps/local/Cargo.toml").read_text("utf-8"))["package"]["version"]
    if local != viewer:
        raise ValueError(f"Local viewer version {local} (apps/local/Cargo.toml) differs from Viewer version {viewer}")
    locked = [p.get("version") for p in tomllib.loads((root / "apps/local/Cargo.lock").read_text("utf-8")).get("package", [])
              if p.get("name") == "rnl-viewer-local"]
    if locked != [viewer]:
        raise ValueError(f"apps/local/Cargo.lock locks rnl-viewer-local at {locked}, not the Viewer version {viewer}")
    extension = root / "apps/vscode"
    vscode = json.loads((extension / "package.json").read_text("utf-8"))["version"]
    if vscode != viewer:
        raise ValueError(f"VS Code extension version {vscode} (apps/vscode/package.json) differs from Viewer version {viewer}")
    npm_lock = json.loads((extension / "package-lock.json").read_text("utf-8"))
    if npm_lock.get("version") != viewer or npm_lock["packages"][""].get("version") != viewer:
        raise ValueError(f"apps/vscode/package-lock.json must match the Viewer version {viewer}")
    for version in (core, viewer):
        if not SEMVER.fullmatch(version):
            raise ValueError(f"Invalid release version: {version}")
    return {"core": core, "viewer": viewer}


def validate(line, tag=None, require_notes=False, root=ROOT):
    version = versions(root)[line]
    if tag and tag != f"{line}-v{version}":
        raise ValueError(f"Tag {tag} does not match {line} version {version}")
    notes = root / ("release-notes/core" if line == "core" else "apps/desktop/release-notes") / f"{version}.md"
    if require_notes and (not notes.is_file() or not notes.read_text("utf-8").strip()):
        raise ValueError(f"Missing release notes: {notes}")
    return version


def sums(directory):
    directory = Path(directory)
    files = sorted(p for p in directory.iterdir() if p.is_file() and p.name != "SHA256SUMS.txt")
    if not files:
        raise ValueError(f"No release files in {directory}")
    (directory / "SHA256SUMS.txt").write_text("".join(
        f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.name}\n" for p in files), encoding="utf-8", newline="\n")


def verify_vsix(vsix, public_packages, root=ROOT):
    """Check a universal Viewer release VSIX against the checkout and verified public package directory."""
    version = validate("viewer", root=root)
    expected_name = f"RNL-Viewer-{version}-vscode.vsix"
    if vsix.name != expected_name:
        raise ValueError(f"Expected the VSIX to be named {expected_name}")
    size = vsix.stat().st_size
    if size > VSIX_MAX_BYTES:
        raise ValueError(f"The VSIX exceeds the {VSIX_MAX_BYTES // 1024**2} MiB release limit ({size} bytes)")
    bundle_packages.check(public_packages, pinned=packages.locks(root))
    bundled = {file.relative_to(public_packages).as_posix(): file
               for file in public_packages.rglob("*") if file.is_file()}
    catalogs = [f"{stem}{locale}.json" for stem in ("package.nls", "l10n/bundle.l10n") for locale in VSCODE_LOCALES]
    prefix = "extension/dist/public-packages/"
    required = {
        "[Content_Types].xml", "extension.vsixmanifest", "extension/package.json", "extension/readme.md",
        "extension/LICENSE.txt", "extension/dist/extension.js", "extension/dist/page/index.html",
        "extension/dist/page/core/worker.bundle.js", "extension/dist/page/core/rnl_runtime_wasm.wasm",
        "extension/dist/page/solver-worker.bundle.js", "extension/dist/page/core/rnl_solver_wasm.wasm",
        *(f"extension/{name}" for name in catalogs), *(prefix + name for name in bundled),
    }
    with zipfile.ZipFile(vsix) as archive:
        files = [entry for entry in archive.infolist() if not entry.is_dir()]
        actual = {entry.filename: entry for entry in files}
        if len(actual) != len(files):
            raise ValueError("The VSIX contains duplicate entries")
        missing = sorted(name for name in required if name not in actual or not actual[name].file_size)
        if missing:
            raise ValueError(f"The VSIX is missing required content: {', '.join(missing)}")
        if {name.removeprefix(prefix) for name in actual if name.startswith(prefix)} != set(bundled):
            raise ValueError("The VSIX public package file list differs from the verified bundle")
        manifest = json.loads(archive.read("extension/package.json"))
        source_manifest = json.loads((root / "apps/vscode/package.json").read_text("utf-8"))
        identity = ElementTree.fromstring(archive.read("extension.vsixmanifest")).find(".//{*}Identity")
        if (any(manifest.get(key) != source_manifest[key] for key in ("version", "name", "publisher"))
                or identity is None or identity.get("Version") != version or identity.get("Id") != manifest["name"]
                or identity.get("Publisher") != manifest["publisher"]
                or identity.get("TargetPlatform") not in (None, "universal")):
            raise ValueError("The VSIX metadata must identify the universal extension at the Viewer version")
        sources = {f"extension/{name}": root / "apps/vscode" / name for name in catalogs}
        sources["extension/LICENSE.txt"] = root / "apps/desktop/LICENSE.txt"
        sources.update({prefix + name: file for name, file in bundled.items()})
        for name, source in sources.items():
            if actual[name].file_size != source.stat().st_size or archive.read(name) != source.read_bytes():
                raise ValueError(f"{name} in the VSIX differs from its source file")
    print(f"Verified {vsix.name}: {size} bytes ({size / 1024**2:.2f} MiB), {len(catalogs)} localization catalogs")


def package(exe, target, out):
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        stage = Path(tmp)
        shutil.copy2(exe, stage / ("rnl.exe" if "windows" in target else "rnl"))
        shutil.copy2(ROOT / "LICENSE", stage / "LICENSE")
        (stage / "LICENSES").mkdir()
        for name in ("CC0-1.0.txt", "OFL-1.1.txt"):
            shutil.copy2(ROOT / "LICENSES" / name, stage / "LICENSES" / name)
        (stage / "NOTICE.txt").write_text(
            "RNL code: MIT. Bundled standard packages: CC0-1.0.\n"
            "Noto Sans SC font metrics: Copyright 2014-2021 Adobe (http://www.adobe.com/).\n"
            "Noto is a trademark of Google Inc. Licensed under the SIL Open Font License 1.1.\n",
            encoding="utf-8", newline="\n")
        files = sorted(p for p in stage.rglob("*") if p.is_file())
        if "windows" in target:
            dest = out / f"rnl-{target}.zip"
            with zipfile.ZipFile(dest, "w", zipfile.ZIP_DEFLATED) as archive:
                for path in files:
                    archive.write(path, path.relative_to(stage))
        else:
            dest = out / f"rnl-{target}.tar.gz"
            with tarfile.open(dest, "w:gz") as archive:
                for path in files:
                    entry = archive.gettarinfo(str(path), arcname=path.relative_to(stage).as_posix())
                    entry.mode = 0o755 if path.name == "rnl" else 0o644
                    with path.open("rb") as source:
                        archive.addfile(entry, source)
    sums(out)
    print(dest)


def run(exe, *args):
    result = subprocess.run([str(exe), *map(str, args)], cwd=ROOT, capture_output=True)
    return result.returncode, result.stdout, result.stderr


def smoke(exe, version, commit):
    code, stdout, stderr = run(exe, "--version")
    assert (code, stdout.strip(), stderr) == (0, f"rnl {version} ({commit})".encode(), b""), (code, stdout, stderr)
    case = ROOT / "tests/conformance/cases-0.4/from-0.2/01-rc-lowpass.sp"
    code, stdout, stderr = run(exe, "check", case)
    assert code == 0 and b"0 errors, 0 violations, 0 warnings" in stdout and not stderr, (code, stdout, stderr)
    code, stdout, stderr = run(exe, "check", ROOT / "tests/conformance/cases-0.4/from-0.2/12-diagnostics.sp")
    assert code == 1 and b"error " in stdout and b"no-such-package" in stdout, (code, stdout, stderr)
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp)
        result = run(exe, "render", case, "-o", out / "svg")
        assert result[0] == 0, result
        svgs = list((out / "svg").glob("*.svg"))
        assert svgs and all(b"<svg" in p.read_bytes() for p in svgs)
        result = run(exe, "solve", case, "-o", out / "solved", "--solver-options", "time_limit=none")
        assert result[0] == 0 and (out / "solved" / case.name).is_file(), result
    print(f"Smoke passed: {exe}")


def compare(exe, reference):
    cases = sorted(p for folder in ("cases-0.4/from-0.2", "cases-0.4/from-0.3")
                   for p in (ROOT / "tests/conformance" / folder).iterdir() if p.suffix in (".sp", ".scs"))
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp) / "svg"
        for case in cases:
            for command in ("check", "view", "render"):
                args = [command, case] + (["-o", out] if command == "render" else [])
                def capture(binary):
                    if out.exists():
                        shutil.rmtree(out)
                    result = run(binary, *args)
                    files = {str(p.relative_to(out)): p.read_bytes() for p in out.rglob("*") if p.is_file()}
                    return result, files
                assert capture(exe) == capture(reference), f"Different output: {command} {case}"
    print(f"Byte-identical check/view/render results, exit codes and SVGs for {len(cases)} conformance files")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    check = commands.add_parser("validate")
    check.add_argument("line", choices=("core", "viewer"))
    check.add_argument("--tag")
    check.add_argument("--require-notes", action="store_true")
    vsix = commands.add_parser("verify-vsix")
    vsix.add_argument("file", type=Path)
    vsix.add_argument("--packages", type=Path, required=True)
    pack = commands.add_parser("package")
    pack.add_argument("--exe", type=Path, required=True)
    pack.add_argument("--target", choices=TARGETS, required=True)
    pack.add_argument("--out", type=Path, required=True)
    test = commands.add_parser("smoke")
    test.add_argument("--exe", type=Path, required=True)
    test.add_argument("--version", required=True)
    test.add_argument("--commit", required=True)
    diff = commands.add_parser("compare")
    diff.add_argument("--exe", type=Path, required=True)
    diff.add_argument("--reference", type=Path, required=True)
    checksums = commands.add_parser("sums")
    checksums.add_argument("directory", type=Path)
    args = parser.parse_args()
    if args.command == "validate":
        version = validate(args.line, args.tag, args.require_notes)
        print(version)
        if os.environ.get("GITHUB_OUTPUT"):
            with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as output:
                output.write(f"version={version}\n")
    elif args.command == "verify-vsix":
        verify_vsix(args.file, args.packages)
    elif args.command == "package":
        package(args.exe, args.target, args.out)
    elif args.command == "smoke":
        smoke(args.exe.resolve(), args.version, args.commit)
    elif args.command == "compare":
        compare(args.exe.resolve(), args.reference.resolve())
    else:
        sums(args.directory)


if __name__ == "__main__":
    main()
