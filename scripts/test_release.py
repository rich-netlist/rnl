"""Release gates must reject mismatches before any publishing job can run."""
import json
import hashlib
from pathlib import Path, PurePosixPath
import tempfile
import unittest
import tarfile
import zipfile
from unittest.mock import patch

from bundle_packages import LICENSE_FILES, LOCK
from release import TARGETS, package, validate, verify_vsix, versions


class ReleaseVersions(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        (self.root / "apps/desktop").mkdir(parents=True)
        (self.root / "Cargo.toml").write_text('[workspace.package]\nversion = "0.2.0"\n')
        (self.root / "apps/desktop/Cargo.toml").write_text('[package]\nversion = "0.1.5"\n')
        (self.root / "apps/desktop/tauri.conf.json").write_text(json.dumps({"version": "0.1.5"}))
        (self.root / "apps/local").mkdir(parents=True)
        (self.root / "apps/local/Cargo.toml").write_text('[package]\nname = "rnl-viewer-local"\nversion = "0.1.5"\n')
        (self.root / "apps/local/Cargo.lock").write_text(
            'version = 4\n\n[[package]]\nname = "rnl-viewer-local"\nversion = "0.1.5"\n\n[[package]]\nname = "other"\nversion = "1.0.0"\n')
        (self.root / "apps/vscode").mkdir(parents=True)
        (self.root / "apps/vscode/package.json").write_text(
            '{"version":"0.1.5","name":"rnl-viewer","publisher":"rich-netlist"}')
        (self.root / "apps/vscode/package-lock.json").write_text(
            '{"version":"0.1.5","packages":{"":{"version":"0.1.5"}}}')

    def test_independent_versions_and_tags(self):
        self.assertEqual(versions(self.root), {"core": "0.2.0", "viewer": "0.1.5"})
        for line, tag in (("core", "core-v0.2.0"), ("viewer", "viewer-v0.1.5")):
            self.assertEqual(validate(line, tag, root=self.root), tag.split("-v")[1])

    def test_mismatched_and_retired_tags_fail(self):
        for line, tag in (("core", "core-v0.1.5"), ("viewer", "viewer-v0.2.0"),
                          ("core", "runtime-v0.2.0"), ("core", "core-v0.2.0;echo bad")):
            with self.subTest(line=line, tag=tag), self.assertRaises(ValueError):
                validate(line, tag, root=self.root)

    def test_viewer_config_mismatch_fails(self):
        (self.root / "apps/desktop/tauri.conf.json").write_text('{"version":"0.2.0"}')
        with self.assertRaises(ValueError):
            validate("viewer", root=self.root)

    def test_local_viewer_takes_the_viewer_version(self):
        (self.root / "apps/local/Cargo.toml").write_text('[package]\nname = "rnl-viewer-local"\nversion = "0.1.0"\n')
        with self.assertRaisesRegex(ValueError, "Local viewer version 0.1.0"):
            validate("viewer", root=self.root)
        (self.root / "apps/local/Cargo.toml").write_text('[package]\nname = "rnl-viewer-local"\nversion = "0.1.5"\n')
        (self.root / "apps/local/Cargo.lock").write_text('version = 4\n\n[[package]]\nname = "rnl-viewer-local"\nversion = "0.1.0"\n')
        with self.assertRaisesRegex(ValueError, "Cargo.lock"):
            validate("viewer", root=self.root)

    def test_notes_are_required_for_each_line(self):
        for line, directory, version in (("core", "release-notes/core", "0.2.0"),
                                         ("viewer", "apps/desktop/release-notes", "0.1.5")):
            with self.assertRaises(ValueError):
                validate(line, require_notes=True, root=self.root)
            notes = self.root / directory / f"{version}.md"
            notes.parent.mkdir(parents=True)
            notes.write_text("Changes\n")
            self.assertEqual(validate(line, require_notes=True, root=self.root), version)

    def test_vscode_manifest_and_lock_take_the_viewer_version(self):
        for name in ("package.json", "package-lock.json"):
            manifest = self.root / "apps/vscode" / name
            original = manifest.read_text()
            manifest.write_text(original.replace("0.1.5", "0.1.0"))
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, name):
                validate("viewer", root=self.root)
            manifest.write_text(original)

    def test_vsix_requires_the_universal_viewer_and_verified_files(self):
        extension = self.root / "apps/vscode"
        (extension / "l10n").mkdir()
        (self.root / "apps/desktop/LICENSE.txt").write_bytes(b"MIT and OFL")
        files = {name: b"content" for name in (
            "[Content_Types].xml", "extension/readme.md", "extension/dist/extension.js",
            "extension/dist/page/index.html", "extension/dist/page/core/worker.bundle.js",
            "extension/dist/page/core/rnl_runtime_wasm.wasm", "extension/dist/page/solver-worker.bundle.js",
            "extension/dist/page/core/rnl_solver_wasm.wasm",
        )}
        files["extension/package.json"] = (extension / "package.json").read_bytes()
        files["extension/LICENSE.txt"] = (self.root / "apps/desktop/LICENSE.txt").read_bytes()
        identity = b'<PackageManifest><Metadata><Identity Id="rnl-viewer" Version="0.1.5" Publisher="rich-netlist"/></Metadata></PackageManifest>'
        files["extension.vsixmanifest"] = identity
        for stem in ("package.nls", "l10n/bundle.l10n"):
            for suffix in ("", ".de", ".es", ".fr", ".ja", ".ko", ".zh-cn", ".zh-tw"):
                name = f"{stem}{suffix}.json"
                files[f"extension/{name}"] = b'{"message":"Welcome"}'
                (extension / name).write_bytes(files[f"extension/{name}"])
        bundle = self.root / "public-packages"
        primary = "eda-style/0.2/eda-style.rnl"
        bundled_files = {primary: b"package fixture", **{
            f"LICENSES/{PurePosixPath(name).name}": b"licence fixture" for name in LICENSE_FILES
        }}
        licenses = [{"path": name, "sha256": hashlib.sha256(data).hexdigest()}
                    for name, data in bundled_files.items() if name.startswith("LICENSES/")]
        digest = hashlib.sha256(bundled_files[primary]).hexdigest()
        pin = {"name": "eda-style", "version": "0.2", "sha256": digest}
        (self.root / "packages.lock.json").write_text(json.dumps({"packages": [pin]}))
        bundled_files[LOCK] = json.dumps({
            "packages": [{**pin, "files": [{"path": "eda-style.rnl", "sha256": digest}]}],
            "licenses": licenses,
        }).encode()
        for name, data in bundled_files.items():
            dest = bundle / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(data)
            files[f"extension/dist/public-packages/{name}"] = data
        vsix = self.root / "RNL-Viewer-0.1.5-vscode.vsix"

        def write_archive(entries):
            with zipfile.ZipFile(vsix, "w") as archive:
                for name, data in entries.items():
                    archive.writestr(name, data)

        write_archive(files)
        verify_vsix(vsix, bundle, self.root)
        for name, data, error in (
            ("extension/l10n/bundle.l10n.ko.json", b"", "missing required content"),
            ("extension/LICENSE.txt", None, "missing required content"),
            (f"extension/dist/public-packages/{primary}", b"wrong package", "differs from its source"),
            ("extension.vsixmanifest", identity.replace(b"0.1.5", b"0.1.4"), "universal extension"),
        ):
            changed = {**files, name: data}
            if data is None:
                del changed[name]
            write_archive(changed)
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, error):
                verify_vsix(vsix, bundle, self.root)
        with patch("release.VSIX_MAX_BYTES", vsix.stat().st_size - 1), self.assertRaisesRegex(ValueError, "release limit"):
            verify_vsix(vsix, bundle, self.root)

    def test_archives_include_all_licences_and_checksums(self):
        exe = self.root / "test-executable"
        exe.write_bytes(b"release packaging fixture")
        exe.chmod(0o755)
        for target in TARGETS:
            out = self.root / target
            package(exe, target, out)
            windows = "windows" in target
            name = f"rnl-{target}" + (".zip" if windows else ".tar.gz")
            archive = out / name
            if windows:
                with zipfile.ZipFile(archive) as contents:
                    files = {entry: contents.read(entry) for entry in contents.namelist()}
            else:
                with tarfile.open(archive) as contents:
                    files = {entry.name: contents.extractfile(entry).read() for entry in contents.getmembers()}
                    self.assertTrue(contents.getmember("rnl").mode & 0o111)
            self.assertEqual(set(files), {"rnl.exe" if windows else "rnl", "LICENSE", "NOTICE.txt",
                                          "LICENSES/CC0-1.0.txt", "LICENSES/OFL-1.1.txt"})
            self.assertIn(b"Copyright 2014-2021 Adobe", files["NOTICE.txt"])
            self.assertEqual((out / "SHA256SUMS.txt").read_text(),
                             f"{hashlib.sha256(archive.read_bytes()).hexdigest()}  {name}\n")


if __name__ == "__main__":
    unittest.main()
