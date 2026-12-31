"""Release download links, including earlier tags that only shipped Windows files."""
import importlib.util
import json
import re
import subprocess
import unittest
from html.parser import HTMLParser
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("site_build", Path(__file__).with_name("build.py"))
build = importlib.util.module_from_spec(spec)
spec.loader.exec_module(build)


class Navigation(HTMLParser):
    """Read the primary links, section links and first-level section headings."""

    def __init__(self, html):
        super().__init__()
        self.pages = []
        self.contents = []
        self.sections = []
        self.section_stack = []
        self.nav = None
        self.link = None
        self.feed(html)

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == "nav":
            self.nav = "pages" if "pages" in attrs.get("class", "").split() else attrs.get("id")
        if tag == "a" and self.nav in ("pages", "toc"):
            self.link = {"href": attrs.get("href"), "text": "", "class": attrs.get("class", ""), "current": attrs.get("aria-current")}
        if tag == "section":
            self.section_stack.append(attrs.get("id"))
        if tag == "h2" and len(self.section_stack) == 1:
            self.sections.append(self.section_stack[-1])

    def handle_data(self, data):
        if self.link is not None:
            self.link["text"] += data

    def handle_endtag(self, tag):
        if tag == "a" and self.link is not None:
            (self.pages if self.nav == "pages" else self.contents).append(self.link)
            self.link = None
        if tag == "nav":
            self.nav = None
        if tag == "section":
            self.section_stack.pop()


class SiteNavigation(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = Path(__file__).resolve().parents[1]
        cls.template = (root / "scripts/spec/page.html").read_text(encoding="utf-8")
        cls.labels = {code: locale["messages"] for code, locale in build.I18N.locales.items()}
        with patch.object(build, "has_linux_release", return_value=False):
            cls.built = build.build(None)

    def test_each_page_has_the_analytics_beacon_once_and_nothing_else_has_it(self):
        beacon = build.BEACON
        self.assertIn("static.cloudflareinsights.com/beacon.min.js", beacon)
        self.assertIn('{"token": "3bf33d274933451cb7da368d04902cdb"}', beacon)
        published = [prefix for code, prefix in build.LANGS if code in build.I18N.published]
        self.assertGreaterEqual(len(published), 2)
        pages = {prefix + page for prefix in published for page in build.PAGES}
        for path in sorted(pages):
            html = self.built[path]
            self.assertEqual(html.count("cloudflareinsights"), 1, path)
            self.assertEqual(html.count(beacon), 1, path)
            self.assertTrue(html.endswith(beacon + "\n</body>\n</html>\n") or (beacon + "\n</body>") in html, path)
        # the single-file versions are read offline, and the pages that lead elsewhere only lead: none
        others = [path for path, text in self.built.items() if path.endswith(".html") and path not in pages]
        self.assertTrue(any(path.endswith("-standalone.html") for path in others))
        self.assertTrue(any("/" not in path for path in others))
        for path in others:
            self.assertNotIn("cloudflareinsights", self.built[path], path)

    def test_a_page_without_one_body_end_has_no_place_for_the_beacon(self):
        with self.assertRaises(build.BuildError):
            build.with_beacon("<html><body></body><body></body></html>", "x.html")
        with self.assertRaises(build.BuildError):
            build.with_beacon("<html></html>", "x.html")
        self.assertEqual(build.with_beacon("<body>x</body>", "x.html"), "<body>x" + build.BEACON + "\n</body>")

    def test_primary_navigation_matches_the_standard_in_both_languages(self):
        pages = list(build.PAGES)
        for lang in ("zh", "en"):
            expected = self.template.replace("$site-root$", "./")
            for field, label in (("intro", "intro"), ("tour", "tour"), ("spec", "spec"), ("packages", "packages"), ("gallery", "gallery"), ("tools", "tools"), ("agents", "agents")):
                expected = expected.replace(f"${field}-label$", self.labels[lang][label])
            expected = Navigation(expected).pages
            for link in expected:
                link["href"] = "spec/" if link["href"] == "#top" else link["href"].removeprefix("./") or "./"
            for page in pages:
                with self.subTest(lang=lang, page=page):
                    actual = Navigation(self.built[f"{lang}/{page}"]).pages
                    self.assertEqual([(a["href"], a["text"]) for a in actual], [(a["href"], a["text"]) for a in expected])
                    for link in actual:
                        current = link["href"] == ("./" if page == "index.html" else page)
                        self.assertEqual("is-on" in link["class"].split(), current)
                        self.assertEqual(link["current"], "page" if current else None)

    def test_contents_cover_first_level_sections_and_keep_the_hero_full_width(self):
        for lang in ("zh", "en"):
            for page in ("index.html", "language.html", "tools.html", "agents.html"):
                with self.subTest(lang=lang, page=page):
                    html = self.built[f"{lang}/{page}"]
                    parsed = Navigation(html)
                    self.assertEqual([a["href"] for a in parsed.contents], [f"#{s}" for s in parsed.sections])
                    self.assertLess(html.index('id="top"'), html.index('<div class="layout">'))
                    self.assertNotIn("toc-page", html)

    def test_shared_navigation_css_keeps_the_standard_values(self):
        css = (Path(__file__).parent / "src/assets/intro.css").read_text(encoding="utf-8")
        for selector in (".topbar", ".topbar-in", ".pages", ".pages a", ".pages a:hover", ".pages a.is-on", ".layout", "#toc", "#toc ul ul", "#toc a.here"):
            rule = re.escape(selector) + r"\s*\{([^}]+)\}"
            self.assertEqual(re.search(rule, css)[1], re.search(rule, self.template)[1], selector)

    def test_plainanalog_footer_badge_matches_locale_and_standalone_pages(self):
        for lang in build.I18N.published:
            expected_href = "https://plain-analog.github.io/zh/" if lang == "zh" else "https://plain-analog.github.io/"
            expected_light = "card-included-zh-light.svg" if lang == "zh" else "card-included-light.svg"
            expected_dark = "card-included-zh-dark.svg" if lang == "zh" else "card-included-dark.svg"
            expected_width = 'width="227" height="40"' if lang == "zh" else 'width="236" height="40"'
            expected_alt = 'alt="PlainAnalog 已收录"' if lang == "zh" else 'alt="Included in PlainAnalog Design Flow"'
            pill_light = "included-zh-light.svg" if lang == "zh" else "included-light.svg"
            pill_dark = "included-zh-dark.svg" if lang == "zh" else "included-dark.svg"
            pill_width = 'width="146" height="24"' if lang == "zh" else 'width="170" height="24"'
            pill_alt = 'alt="PlainAnalog 收录"' if lang == "zh" else 'alt="PlainAnalog Included"'
            expected_dt = "生态" if lang == "zh" else "Ecosystem"
            for page, single in build.PAGES.items():
                for target in (page, single) if single else (page,):
                    with self.subTest(lang=lang, page=target):
                        html = self.built[f"{lang}/{target}"]
                        for marker in ("{{plain-analog-badge}}", "{{plain-analog-pill}}", "{{plain-analog-hero-badge}}", "{{plain-analog-dt}}"):
                            self.assertNotIn(marker, html)
                        topbar = re.search(r'<header class="topbar">.*?</header>', html, re.S)
                        self.assertIsNotNone(topbar)
                        tb_head = topbar.group(0)
                        self.assertIn(f'<a class="eco-badge eco-badge-pill" href="{expected_href}" rel="noopener">', tb_head)
                        self.assertIn(f'class="eco-badge-light" src="https://plain-analog.github.io/badges/v1/{pill_light}"', tb_head)
                        self.assertIn(f'class="eco-badge-dark" src="https://plain-analog.github.io/badges/v1/{pill_dark}"', tb_head)
                        self.assertEqual(tb_head.count(pill_width), 2)
                        self.assertEqual(tb_head.count(pill_alt), 2)
                        self.assertNotIn("eco-badge theme-logo", tb_head)
                        footer = re.search(r'<footer class="foot">.*?</footer>', html, re.S)
                        self.assertIsNotNone(footer)
                        foot = footer.group(0)
                        self.assertIn(f'<a class="eco-badge" href="{expected_href}" rel="noopener">', foot)
                        self.assertIn(f'class="eco-badge-light" src="https://plain-analog.github.io/badges/v1/{expected_light}"', foot)
                        self.assertIn(f'class="eco-badge-dark" src="https://plain-analog.github.io/badges/v1/{expected_dark}"', foot)
                        self.assertEqual(foot.count(expected_width), 2)
                        self.assertEqual(foot.count(expected_alt), 2)
                        self.assertNotIn("theme-logo", foot)
                        if page == "index.html":
                            tb = re.search(r'<div class="tb-badge">.*?</div>', html, re.S)
                            self.assertIsNotNone(tb)
                            row = tb.group(0)
                            self.assertIn(f"<dt>{expected_dt}</dt>", row)
                            self.assertIn(f'<a class="eco-badge" href="{expected_href}" rel="noopener">', row)
                            self.assertIn(f'src="https://plain-analog.github.io/badges/v1/{expected_light}"', row)
                            self.assertIn(f'src="https://plain-analog.github.io/badges/v1/{expected_dark}"', row)
                            self.assertNotIn('loading="lazy"', row)
                            self.assertNotIn("theme-logo", row)
                        if lang != "zh":
                            self.assertNotIn("card-included-zh", foot)
                            self.assertNotIn("included-zh", tb_head)
                        if lang == "en":
                            if target == page:
                                self.assertEqual(build.check_leaks(html, f"{target} (en)", "en"), [])
                            else:
                                self.assertEqual(build.check_leaks(foot, f"{target} (en)", "en"), [])
                                self.assertEqual(build.check_leaks(tb_head, f"{target} (en)", "en"), [])
                                self.assertIsNone(build.CJK.search(foot))
                        if target == single:
                            self.assertIn(".eco-badge-dark", html)


class ReleaseDownloads(unittest.TestCase):
    def test_macos_requires_app_and_dmg_in_the_selected_tag(self):
        for targets, expected in [(["app", "dmg"], True), (["dmg"], False), (["nsis", "msi"], False)]:
            with self.subTest(targets=targets), patch.object(build.subprocess, "run", return_value=SimpleNamespace(stdout=json.dumps({"bundle": {"targets": targets}}))) as run:
                self.assertEqual(build.has_macos_release("0.2.0"), expected)
                self.assertEqual(run.call_args.args[0], ["git", "show", "viewer-v0.2.0:apps/desktop/tauri.macos.conf.json"])
        with patch.object(build.subprocess, "run", side_effect=subprocess.CalledProcessError(128, "git")):
            self.assertFalse(build.has_macos_release("0.1.4"))
        with patch.object(build.subprocess, "run") as run:
            self.assertFalse(build.has_macos_release(None))
            run.assert_not_called()

    def test_bilingual_macos_links_are_independent_of_linux_and_absent_from_old_tags(self):
        for version, macos in [("0.2.0", True), ("0.1.4", False), (None, False)]:
            for linux in [True, False]:
                with self.subTest(version=version, macos=macos, linux=linux), patch.object(build, "has_macos_release", return_value=macos), patch.object(build, "has_linux_release", return_value=linux):
                    pages = build.build(version)
                    for language in ["en", "zh"]:
                        html = pages[f"{language}/tools.html"]
                        self.assertEqual("-macos-arm64.dmg\"" in html, macos)
                        self.assertEqual("-macos-x86_64.dmg\"" in html, macos)
                        self.assertNotIn("<!--macos-release-->", html)
                        self.assertNotIn("{{viewer-", html)
                        if macos:
                            self.assertIn("xattr -dr com.apple.quarantine", html)
                            self.assertIn("apps/desktop/README.md#macos-downloads-and-installation", html)

    def test_macos_blocks_obey_the_release_markup_rules(self):
        self.assertEqual(build.check_release("<!--macos-release-->{{viewer-tag}}<!--/macos-release-->", "test"), [])
        self.assertTrue(build.check_release("<!--macos-release-->{{viewer-tag}}", "test"))
        self.assertTrue(build.check_release("<!--no-macos-release-->{{viewer-tag}}<!--/no-macos-release-->", "test"))

    def test_the_public_packages_need_their_script_in_the_selected_tag(self):
        with patch.object(build.subprocess, "run", return_value=SimpleNamespace(stdout="")) as run:
            self.assertTrue(build.has_packages_release("0.5.2"))
            self.assertEqual(run.call_args.args[0], ["git", "cat-file", "-e", "viewer-v0.5.2:scripts/bundle_packages.py"])
        with patch.object(build.subprocess, "run", side_effect=subprocess.CalledProcessError(128, "git")):
            self.assertFalse(build.has_packages_release("0.5.1"))
        with patch.object(build.subprocess, "run") as run:
            self.assertFalse(build.has_packages_release(None))
            run.assert_not_called()

    def test_bilingual_downloads_with_the_public_packages_only_for_tags_that_have_them(self):
        files = ["-with-packages-windows-x64.zip", "-with-packages-linux-x86_64.AppImage", "-linux-public-packages.deb",
                 "-with-packages-macos-arm64.dmg", "-with-packages-macos-x86_64.dmg"]
        for version, packages in [("0.5.2", True), ("0.5.1", False), (None, False)]:
            with self.subTest(version=version), patch.object(build, "has_packages_release", return_value=packages),                     patch.object(build, "has_linux_release", return_value=True), patch.object(build, "has_macos_release", return_value=True):
                pages = build.build(version)
                for language in ["en", "zh", "de"]:
                    html = pages[f"{language}/tools.html"]
                    self.assertNotIn("<!--packages-release-->", html)
                    self.assertNotIn("{{viewer-", html)
                    for name in files:
                        self.assertEqual(f"RNL-Viewer-{version}{name}\"" in html, packages, name)
                    self.assertEqual('id="package-downloads"' in html, packages)
                    if packages:
                        self.assertIn("viewer-v0.5.2/RNL-Viewer-0.5.2-linux-public-packages.deb", html)
                        self.assertIn("sudo apt install ./RNL-Viewer-0.5.2-linux-public-packages.deb", html)

    def test_the_blocks_of_the_public_packages_obey_the_release_markup_rules(self):
        self.assertEqual(build.check_release("<!--packages-release-->{{viewer-tag}}<!--/packages-release-->", "test"), [])
        self.assertTrue(build.check_release("<!--packages-release-->{{viewer-tag}}", "test"))
        self.assertTrue(build.check_release("<!--no-packages-release-->{{viewer-tag}}<!--/no-packages-release-->", "test"))

    def test_linux_requires_both_packages_in_the_selected_tag(self):
        for targets, expected in [(["appimage", "deb"], True), (["nsis", "msi"], False), (["deb"], False)]:
            config = SimpleNamespace(stdout=json.dumps({"bundle": {"targets": targets}}))
            with self.subTest(targets=targets), patch.object(build.subprocess, "run", return_value=config) as run:
                self.assertEqual(build.has_linux_release("0.1.2"), expected)
                self.assertEqual(run.call_args.args[0], ["git", "show", "viewer-v0.1.2:apps/desktop/tauri.linux.conf.json"])

    def test_missing_config_or_no_release_has_no_linux_links(self):
        with patch.object(build.subprocess, "run", side_effect=subprocess.CalledProcessError(128, "git")):
            self.assertFalse(build.has_linux_release("0.1.1"))
        with patch.object(build.subprocess, "run") as run:
            self.assertFalse(build.has_linux_release(None))
            run.assert_not_called()

    def test_bilingual_downloads_for_old_new_and_no_release(self):
        for version, linux in [("0.1.1", False), ("0.1.2", True), (None, False)]:
            with self.subTest(version=version), patch.object(build, "has_linux_release", return_value=linux), \
                    patch.object(build, "has_local_release", return_value=True), \
                    patch.object(build, "has_local_packages_release", return_value=True):
                pages = build.build(version)
                for language in ["zh", "en"]:
                    for page in ["tools.html", "rnl-tools-standalone.html"]:
                        html = pages[f"{language}/{page}"]
                        self.assertNotIn("{{viewer-", html)
                        self.assertNotIn("<!--linux-release-->", html)
                        self.assertEqual("-linux-x86_64.AppImage\"" in html, linux)
                        self.assertEqual("-linux-x86_64.deb\"" in html, linux)
                        self.assertEqual("-windows-x64-setup.exe\"" in html, version is not None)
                        # the local viewer for older Linux is in the Linux downloads, and #linux-local lands there or
                        # on the line that says there are none yet
                        self.assertEqual("-linux-x86_64.tar.gz\"" in html, linux)
                        self.assertEqual("-linux-x86_64-with-packages.tar.gz\"" in html, linux)
                        self.assertEqual("-linux-x86_64-with-firefox.tar.gz\"" in html, linux)
                        self.assertEqual(html.count('id="linux-local"'), 1)
                        if linux:
                            self.assertIn("viewer-v0.1.2/rnl-viewer-local-0.1.2-linux-x86_64.tar.gz", html)
                            self.assertIn("viewer-v0.1.2/RNL-Viewer-0.1.2-linux-x86_64.deb", html)
                            self.assertIn("--appimage-extract-and-run", html)
                            self.assertIn("sudo apt install ./RNL-Viewer-0.1.2", html)

    def test_linux_blocks_obey_the_release_markup_rules(self):
        self.assertEqual(build.check_release("<!--linux-release-->{{viewer-tag}}<!--/linux-release-->", "test"), [])
        self.assertTrue(build.check_release("<!--linux-release-->{{viewer-tag}}", "test"))
        self.assertTrue(build.check_release("<!--no-linux-release-->{{viewer-tag}}<!--/no-linux-release-->", "test"))

    def test_the_local_viewer_with_the_packages_needs_its_archive_in_the_selected_tag(self):
        # 0.6.1's script made the plain archive and the one with Firefox; 0.6.2's also the one with the packages
        old = 'made="$name.tar.gz"\n(cd "$out" && sha256sum "$name.tar.gz" ${firefox:+"$name-with-firefox.tar.gz"})\n'
        new = old + 'made="$made $name-with-packages.tar.gz"\n'
        for script, expected in [(old, False), (new, True)]:
            with self.subTest(expected=expected), patch.object(build.subprocess, "run", return_value=SimpleNamespace(stdout=script)) as run:
                self.assertEqual(build.has_local_packages_release("0.6.2"), expected)
                self.assertEqual(run.call_args.args[0], ["git", "show", "viewer-v0.6.2:apps/local/ci/package.sh"])
        with patch.object(build.subprocess, "run", side_effect=subprocess.CalledProcessError(128, "git")):
            self.assertFalse(build.has_local_packages_release("0.5.2"))
        with patch.object(build.subprocess, "run") as run:
            self.assertFalse(build.has_local_packages_release(None))
            run.assert_not_called()

    def test_the_local_viewer_with_the_packages_is_linked_only_for_tags_that_made_it(self):
        for linux, local, shown in [(True, False, False), (True, True, True), (False, True, False)]:
            with self.subTest(linux=linux, local=local), patch.object(build, "has_linux_release", return_value=linux), \
                    patch.object(build, "has_local_release", return_value=True), \
                    patch.object(build, "has_local_packages_release", return_value=local):
                pages = build.build("0.6.1")
                for language in ["zh", "en", "de"]:
                    html = pages[f"{language}/tools.html"]
                    self.assertNotIn("local-packages-release", html)
                    self.assertNotIn("{{viewer-", html)
                    self.assertEqual("rnl-viewer-local-0.6.1-linux-x86_64-with-packages.tar.gz\"" in html, shown)
                    # the local viewer's other two archives stay with the Linux downloads
                    for name in ["-linux-x86_64.tar.gz\"", "-linux-x86_64-with-firefox.tar.gz\""]:
                        self.assertEqual(name in html, linux, name)

    def test_the_local_viewer_needs_its_packing_script_in_the_selected_tag(self):
        with patch.object(build.subprocess, "run", return_value=SimpleNamespace(stdout="")) as run:
            self.assertTrue(build.has_local_release("0.6.0"))
            self.assertEqual(run.call_args.args[0], ["git", "cat-file", "-e", "viewer-v0.6.0:apps/local/ci/package.sh"])
        with patch.object(build.subprocess, "run", side_effect=subprocess.CalledProcessError(128, "git")):
            self.assertFalse(build.has_local_release("0.5.2"))
        with patch.object(build.subprocess, "run") as run:
            self.assertFalse(build.has_local_release(None))
            run.assert_not_called()

    def test_the_local_viewer_is_linked_only_for_tags_that_packed_it(self):
        # a tag with the Linux files but before the local viewer (0.5.2) links the desktop viewer's alone; the local
        # viewer with the packages follows the local viewer, whatever its own check says
        archives = ["-linux-x86_64.tar.gz\"", "-linux-x86_64-with-packages.tar.gz\"", "-linux-x86_64-with-firefox.tar.gz\""]
        for linux, local, shown in [(True, False, False), (True, True, True), (False, True, False)]:
            with self.subTest(linux=linux, local=local), patch.object(build, "has_linux_release", return_value=linux), \
                    patch.object(build, "has_local_release", return_value=local), \
                    patch.object(build, "has_local_packages_release", return_value=True):
                pages = build.build("0.5.2")
                for language in ["zh", "en", "de"]:
                    html = pages[f"{language}/tools.html"]
                    self.assertNotIn("local-release", html)
                    self.assertNotIn("{{viewer-", html)
                    for name in archives:
                        self.assertEqual("rnl-viewer-local-0.5.2" + name in html, shown, name)
                    self.assertEqual('id="linux-local"' in html, shown or not linux)
                    # the desktop viewer's Linux files stay with the Linux downloads
                    for name in ["RNL-Viewer-0.5.2-linux-x86_64.AppImage\"", "RNL-Viewer-0.5.2-linux-x86_64.deb\""]:
                        self.assertEqual(name in html, linux, name)

    def test_the_blocks_of_the_local_viewer_obey_the_release_markup_rules(self):
        self.assertEqual(build.check_release("<!--local-release-->{{viewer-tag}}<!--/local-release-->", "test"), [])
        self.assertTrue(build.check_release("<!--local-release-->{{viewer-tag}}", "test"))
        self.assertTrue(build.check_release("<!--no-local-release-->{{viewer-tag}}<!--/no-local-release-->", "test"))

    def test_the_blocks_of_the_local_viewer_with_the_packages_obey_the_release_markup_rules(self):
        self.assertEqual(build.check_release("<!--local-packages-release-->{{viewer-tag}}<!--/local-packages-release-->", "test"), [])
        self.assertTrue(build.check_release("<!--local-packages-release-->{{viewer-tag}}", "test"))
        self.assertTrue(build.check_release("<!--no-local-packages-release-->{{viewer-tag}}<!--/no-local-packages-release-->", "test"))
        self.assertTrue(build.check_release("<!--linux-release--><!--local-packages-release-->x<!--/local-packages-release--><!--/linux-release-->", "test"))

    def test_vscode_extension_requires_manifest_and_release_workflow_vsix_in_the_selected_tag(self):
        old_wf = 'test "$(find . -maxdepth 1 -type f | wc -l)" -eq 15\n'
        new_wf = 'vsix="RNL-Viewer-$VERSION-vscode.vsix"\n'
        for workflow, expected in [(old_wf, False), (new_wf, True)]:
            with self.subTest(expected=expected), patch.object(
                    build.subprocess, "run", side_effect=[SimpleNamespace(stdout=""), SimpleNamespace(stdout=workflow)]) as run:
                self.assertEqual(build.has_vscode_release("0.6.5"), expected)
                self.assertEqual(run.call_args_list[0].args[0], ["git", "cat-file", "-e", "viewer-v0.6.5:apps/vscode/package.json"])
                self.assertEqual(run.call_args_list[1].args[0], ["git", "show", "viewer-v0.6.5:.github/workflows/viewer-release.yml"])
        with patch.object(build.subprocess, "run", side_effect=subprocess.CalledProcessError(128, "git")):
            self.assertFalse(build.has_vscode_release("0.6.4"))
        with patch.object(build.subprocess, "run") as run:
            self.assertFalse(build.has_vscode_release(None))
            run.assert_not_called()

    def test_serve_mode_requires_serve_source_in_the_selected_tag(self):
        with patch.object(build.subprocess, "run", return_value=SimpleNamespace(stdout="")) as run:
            self.assertTrue(build.has_serve_release("0.6.5"))
            self.assertEqual(run.call_args.args[0], ["git", "cat-file", "-e", "viewer-v0.6.5:apps/desktop/src/serve.rs"])
        with patch.object(build.subprocess, "run", side_effect=subprocess.CalledProcessError(128, "git")):
            self.assertFalse(build.has_serve_release("0.6.4"))
        with patch.object(build.subprocess, "run") as run:
            self.assertFalse(build.has_serve_release(None))
            run.assert_not_called()

    def test_vscode_and_serve_blocks_only_appear_for_tags_that_carry_them(self):
        for version, vscode, serve in [("0.6.5", True, True), ("0.6.4", False, False), (None, False, False)]:
            with self.subTest(version=version, vscode=vscode, serve=serve), \
                    patch.object(build, "has_linux_release", return_value=True), \
                    patch.object(build, "has_macos_release", return_value=True), \
                    patch.object(build, "has_packages_release", return_value=True), \
                    patch.object(build, "has_local_release", return_value=True), \
                    patch.object(build, "has_local_packages_release", return_value=True), \
                    patch.object(build, "has_vscode_release", return_value=vscode), \
                    patch.object(build, "has_serve_release", return_value=serve):
                pages = build.build(version)
                for language in ["en", "zh", "de"]:
                    for page in ["tools.html", "rnl-tools-standalone.html"]:
                        html = pages[f"{language}/{page}"]
                        self.assertNotIn("vscode-release", html)
                        self.assertNotIn("serve-release", html)
                        self.assertNotIn("{{viewer-", html)
                        self.assertEqual('id="vscode"' in html, vscode)
                        self.assertEqual(f"RNL-Viewer-{version}-vscode.vsix\"" in html, vscode)
                        self.assertEqual('id="serve"' in html, serve)
                        if vscode:
                            self.assertIn(f"viewer-v{version}/RNL-Viewer-{version}-vscode.vsix", html)
                            self.assertIn("apps/vscode/README.md", html)
                        if serve:
                            serve_block = html.split('id="serve"', 1)[1].split("</section>", 1)[0]
                            self.assertIn("apps/desktop/README.md#agent-control-in-the-desktop-window", serve_block)
                            self.assertIn("apps/local/README.md", serve_block)
                            self.assertIn("agents.html#panel", serve_block)
                            self.assertIn("rnl-viewer --serve --panel-push", serve_block)
                            self.assertNotIn("apps/desktop/README.md#serve-mode", serve_block)
                        self.assertNotIn("apps/desktop/README.md#serve-mode", html)
                        self.assertNotIn("--serve --no-browser --reload-on-change", html)
                    self.assertNotIn("--serve --no-browser --reload-on-change", pages[f"{language}/agents.html"])

    def test_vscode_and_serve_blocks_obey_the_release_markup_rules(self):
        for name in ("vscode", "serve"):
            self.assertEqual(build.check_release(f"<!--{name}-release-->{{{{viewer-tag}}}}<!--/{name}-release-->", "test"), [])
            self.assertTrue(build.check_release(f"<!--{name}-release-->{{{{viewer-tag}}}}", "test"))
            self.assertTrue(build.check_release(f"<!--no-{name}-release-->{{{{viewer-tag}}}}<!--/no-{name}-release-->", "test"))


class SiteExamples(unittest.TestCase):
    def test_logo_viewer_is_lazy_and_standalone_points_to_published_viewer(self):
        with patch.object(build, "has_linux_release", return_value=False):
            pages = build.build(None)
        for lang in ("zh", "en"):
            self.assertIn('data-viewer-url="../viewer/"', pages[f"{lang}/index.html"])
            self.assertIn(f'data-viewer-url="{build.SITE_URL}viewer/"', pages[f"{lang}/rnl-intro-standalone.html"])
            self.assertNotIn("<iframe", pages[f"{lang}/index.html"])

    def test_examples_are_published_and_linked_in_both_languages(self):
        with patch.object(build, "has_linux_release", return_value=False):
            pages = build.build(None)
        for name in ("ota5t.sp", "ota5t-zh.sp", "ota5t-edits.sp", "ota5t_tb.sp", "ota5t-review.sp", "ota5t-review-bare.sp", "ota5t-review-zh.sp", "ota5t-review-eda.sp"):
            self.assertIn(f"examples/{name}", pages)
        for lang, label in (("zh", "在查看器中打开"), ("en", "Open in viewer")):
            self.assertIn(f'href="../viewer/?url=samples/site/ota5t-review.sp" target="_blank" rel="noopener">{label}</a>', pages[f"{lang}/index.html"])
            self.assertIn(
                f'href="{build.SITE_URL}viewer/?url=samples/site/ota5t-review.sp" target="_blank" rel="noopener">{label}</a>',
                pages[f"{lang}/rnl-intro-standalone.html"],
            )
            self.assertIn(f'href="../viewer/?url=samples/site/ota5t.sp" target="_blank" rel="noopener">{label}</a>', pages[f"{lang}/language.html"])
            self.assertIn(f'href="../viewer/?url=samples/site/ota5t_tb.sp"', pages[f"{lang}/language.html"])
        for lang in build.I18N.published:
            tour = build.viewer_tour(lang)
            self.assertIn(f'href="../viewer/?url=samples/site/cases/{tour}" target="_blank" rel="noopener"', pages[f"{lang}/tools.html"])
            self.assertIn(f'href="{build.SITE_URL}viewer/?url=samples/site/cases/{tour}" target="_blank" rel="noopener"', pages[f"{lang}/rnl-tools-standalone.html"])
            self.assertNotIn("{{viewer-tour}}", pages[f"{lang}/tools.html"])

    def test_check_examples_detects_drift_between_scenes_and_examples(self):
        files = build.sources()
        ex = build.examples()
        self.assertEqual(build.check_examples(files, ex), [])
        drifted = dict(ex, **{"ota5t.sp": ex["ota5t.sp"].replace("treated @AS $TRANSCONDUCTOR_Z_AMPLIFIER", "treated @AS $COMMON_SOURCE_AMPLIFIER")})
        errors = build.check_examples(files, drifted)
        self.assertTrue(any("from U in" in e for e in errors), errors)
        # the lines of the solver's record that the fifth example shows are those of its file
        drifted = dict(ex, **{"ota5t-edits.sp": ex["ota5t-edits.sp"].replace("#M1 @PLACE(2, 16)", "#M1 @PLACE(3, 16)")})
        errors = build.check_examples(files, drifted)
        self.assertTrue(any("E5_LINES" in e for e in errors), errors)

    def test_check_examples_detects_drift_between_the_ota_and_its_files(self):
        files = build.sources()
        ex = build.examples()
        self.assertEqual(build.check_ota(files, ex), [])
        # a statement of the English file, one of the notation, one of the Chinese file, a line of the netlist
        for name, old, new, where in (
                ("ota5t-review.sp", "%cm1 = #M3(ref) and #M4(out) treated @AS $CURRENT_MIRROR_P;", "%cm1 = #M3(ref) and #M4(out) treated @AS $MIRRORED_LAYOUT;", "T[cm1]"),
                ("ota5t-review-bare.sp", "%dp1 = #M1(left) #M2(right) #M5(tail) @AS $DIFFERENTIAL_PAIR_N;", "%dp1 = #M1(left) #M2(right) #M5(tail) @AS $DIFFERENTIAL_PAIR_P;", "T[dp]"),
                ("ota5t-review-zh.sp", "#M5:d 有 @电流(\"流入\")", "#M5:d 有 @电流(\"流出\")", "TZ[cur]"),
                ("ota5t-review.sp", "M5 tail vbias vss  vss nch W=4u L=1u", "M5 tail vbias vss  vss nch W=8u L=1u", "lines")):
            self.assertIn(old, ex[name])
            errors = build.check_ota(files, dict(ex, **{name: ex[name].replace(old, new)}))
            self.assertTrue(any(where in e for e in errors), (where, errors))
        # a line that the script does not have
        errors = build.check_ota(files, dict(ex, **{"ota5t-review.sp": ex["ota5t-review.sp"].replace("* }\n.ends", "* }\n* one more line\n.ends")}))
        self.assertTrue(any("one more line" in e for e in errors), errors)
        # the core's drawings were made from other files than these: the examples were changed and not drawn again
        errors = build.check_ota(files, dict(ex, **{"ota5t-review.sp": ex["ota5t-review.sp"].replace("W=4u L=0.5u", "W=5u L=0.5u")}))
        self.assertTrue(any("render-examples" in e for e in errors), errors)
        # the simulation was run on a testbench that is not the example's present text
        self.assertEqual(build.check_sim(files, ex), [])
        errors = build.check_sim(files, dict(ex, **{"ota5t-review.sp": ex["ota5t-review.sp"].replace("W=4u L=0.5u", "W=5u L=0.5u")}))
        self.assertTrue(any("ota5t-review-tb.sp" in e for e in errors), errors)
        errors = build.check_ota(files, dict(ex, **{"ota5t-review-eda.sp": ex["ota5t-review-eda.sp"].replace("W=4u L=0.5u", "W=5u L=0.5u")}))
        self.assertTrue(any("ota5t-review-eda.sp" in e for e in errors), errors)

    def test_the_homepage_logo_is_drawn_from_the_present_brand_source_and_caption(self):
        import shutil
        import tempfile
        self.assertEqual(build.check_logo(), [])
        root = Path(__file__).resolve().parent.parent
        with tempfile.TemporaryDirectory() as tmp:
            tmp = Path(tmp)
            (tmp / "brand").mkdir()
            (tmp / "apps" / "web").mkdir(parents=True)
            (tmp / "site" / "src" / "assets" / "brand").mkdir(parents=True)
            shutil.copy(root / "brand" / "rnl-logo.sp", tmp / "brand")
            shutil.copy(root / "apps" / "web" / "build.mjs", tmp / "apps" / "web")
            for name in build.LOGO_FILES:
                shutil.copy(root / "site" / "src" / "assets" / "brand" / name, tmp / "site" / "src" / "assets" / "brand")
            self.assertEqual(build.check_logo(tmp), [])
            # the same files with the other line ends (Git writes CRLF on Windows checkouts, LF elsewhere): the same hash
            for path in (tmp / "brand" / "rnl-logo.sp", tmp / "apps" / "web" / "build.mjs"):
                text = path.read_bytes().replace(b"\r\n", b"\n")
                path.write_bytes(text)
                self.assertEqual(build.check_logo(tmp), [], path.name + " with LF")
                path.write_bytes(text.replace(b"\n", b"\r\n"))
                self.assertEqual(build.check_logo(tmp), [], path.name + " with CRLF")
            # the brand source changed, or the caption of the viewer's interactive logo: the logo has to be drawn again
            (tmp / "brand" / "rnl-logo.sp").write_text((tmp / "brand" / "rnl-logo.sp").read_text(encoding="utf-8").replace("0.36", "0.40"), encoding="utf-8")
            self.assertEqual(len(build.check_logo(tmp)), 2)
            shutil.copy(root / "brand" / "rnl-logo.sp", tmp / "brand")
            build_mjs = tmp / "apps" / "web" / "build.mjs"
            build_mjs.write_text(build_mjs.read_text(encoding="utf-8").replace("logo by RNL", "logo by the RNL"), encoding="utf-8")
            self.assertEqual(len(build.check_logo(tmp)), 2)


if __name__ == "__main__":
    unittest.main()
