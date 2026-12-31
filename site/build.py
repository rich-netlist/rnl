"""Build the static project site in the locales registered in i18n/languages.json.

The pages in src/ are written in English, with each text to translate marked:

    <en>The netlist defines the circuit</en>

The same markup is used in HTML text, in attribute values and in JavaScript strings. The
translations are in the catalogs of i18n/<lang>/site/, one for each file, such as index.html.json,
keyed by the English (decision 0015); timeline.json.json has those of the timeline and of the
releases' summaries, and messages.json the shared messages. A text without a translation is shown
in English; an empty translation remains empty. The shared scripts/site_i18n.py registry generates
menus, fonts and locale output. The build checks that
- groups have an English source, no translation beside it and no duplicate, stray or nested
  language tags;
- the English pages contain no Chinese characters, and no page has content marked as written in
  another language than its own or English, apart from the names of the languages (in the language
  menu, for example). Content for one language only, such as RNL written with the Chinese alias
  package, is between <!--zh-CN--> and <!--/zh-CN--> in a page and between /*zh-CN*/ and /*/zh-CN*/
  in a script, and only the pages of that language have it; what the others say instead is between
  <!--not-zh-CN--> and <!--/not-zh-CN--> (scripts/site_i18n.py).

The page of the tools links to the files of the desktop viewer's newest release. Its version comes
from the newest tag viewer-vX.Y.Z of the repository (a tag with anything after the version, such as
a release candidate's, does not count), or from --viewer-version. The parts of a page between
<!--release--> and <!--/release--> are kept when there is a release, with {{viewer-version}} (such
as 0.1.0) and {{viewer-tag}} (viewer-v0.1.0) filled in; the parts between <!--no-release--> and
<!--/no-release--> are kept when there is none. The build checks that these blocks close and do not
nest, and that the fields are only used in <!--release-->, <!--linux-release-->, <!--macos-release-->,
<!--packages-release-->, <!--local-release-->, <!--local-packages-release-->, <!--vscode-release--> or
<!--serve-release--> blocks.
Linux download blocks are kept only when the selected tag contains tauri.linux.conf.json with both
Linux bundle targets; <!--no-linux-release--> is kept otherwise, including for older Windows-only tags.
The <!--packages-release--> block, the downloads with the public packages, is kept only when the selected tag has
scripts/bundle_packages.py, which the release that carries them runs. The <!--local-release--> blocks, the local
viewer for older Linux among the Linux downloads, are kept only when the Linux ones are and the selected tag has
apps/local/ci/package.sh, which packs it; the <!--local-packages-release--> block, the local viewer with the public
packages, only when they are and that script makes that archive. The <!--vscode-release--> blocks are kept only
when the selected tag has apps/vscode/package.json and its viewer-release workflow packages the VSIX; the
<!--serve-release--> block is kept only when the selected tag has apps/desktop/src/serve.rs.

Output (site/dist/ by default, ignored by Git), for each page in PAGES:
    zh/index.html, zh/language.html, zh/tools.html, zh/packages.html, zh/assets/, zh/*-standalone.html   Chinese
    en/index.html, en/language.html, en/tools.html, en/packages.html, en/assets/, en/*-standalone.html   English
    index.html                                     leads to zh/ or en/, by the browser's first language
    language.html, tools.html, packages.html, *-standalone.html   lead to the same pages under zh/
The standalone files have the styles and scripts inlined and link the other pages to the published
site; packages.html, the gallery of the standard packages, has none. The pages of the standard (zh/spec/
and en/spec/, one folder for each version), the web viewer (viewer/) and the gallery's data (gallery/),
which the pages link to and load, are added by .github/workflows/pages.yml. Each page of PAGES, in each
language, has Cloudflare Web Analytics' beacon (BEACON) before its </body>; the standalone files, the
pages that lead elsewhere and what pages.yml adds have none.

Until 2026-10-18 the Chinese pages were at the root of the site, where their addresses still lead: the
pages at the root that lead elsewhere keep the query and the section of the address, so that an old
link such as tools.html#desktop opens zh/tools.html#desktop. The root itself leads to zh/ when the
browser's first language is Chinese, and to en/ otherwise, or without scripts.
The old addresses of the pages of the standard are kept by scripts/spec/build.py.

Usage, from the repository root (standard library only, and git for the tags):
    python site/build.py              build into site/dist/
    python site/build.py --check      check the sources, write nothing
    python site/build.py --out DIR    build into DIR instead
    python site/build.py --zip FILE   also pack the built site into FILE
    python site/build.py --viewer-version 0.1.0   link the files of this release of the desktop
                                      viewer, whatever the tags say; "none" for no release yet
    python site/build.py --check --rnl PATH       also check and render site/examples/*.sp with rnl
    python site/build.py --incubating             also build the languages that are not published yet
    python site/build.py --online                 the translation status also reads rnl-gallery and rnl-packages

A language is shown, in the menus and to the browsers that ask for it, once i18n/languages.json says it
is `published`; one that is `incubating`, or has no status, is built only with --incubating, for a
preview or a test, and its own pages list it in their menu (decision 0015).
"""
import argparse
from base64 import b64encode
from datetime import date, datetime, timedelta, timezone
from functools import lru_cache
from html import escape
import hashlib
import importlib.util
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(ROOT / "scripts"))
from site_i18n import LANGUAGES as I18N, SHOWN_IN_ENGLISH_BELOW  # noqa: E402
sys.path.insert(0, str(HERE))
from logo_inputs import inputs_hash  # noqa: E402
SRC = HERE / "src"
EXAMPLES = HERE / "examples"
DEFAULT_OUT = HERE / "dist"
SITE_URL = "https://rich-netlist.github.io/rnl/"

# Locale directories come from the shared registry. Legacy root URLs still lead to Chinese pages.
LANGS = [(code, code + "/") for code in I18N.codes]
CODES = I18N.codes
DIRS = dict(LANGS)
HOME = DIRS[I18N.default]
MOVED = DIRS[I18N.legacy]

# Each page and the name of its single-file version; None for a page that has none, such as the
# gallery of the standard packages, which loads its data from gallery/ (site/gallery/build.mjs), and the
# page for agents, whose downloads are written by scripts/skill/build.py.
PAGES = {
    "index.html": "rnl-intro-standalone.html",
    "language.html": "rnl-language-standalone.html",
    "tools.html": "rnl-tools-standalone.html",
    "packages.html": None,
    "gallery.html": None,
    "agents.html": None,
    "timeline.html": None,
    "translation.html": None,
    "glossary.html": None,
}
# Pages added after the Chinese pages moved to zh/ have no old address at the root.
NEW_PAGES = ("agents.html", "gallery.html", "timeline.html", "translation.html", "glossary.html")

GROUP = I18N.group
CJK = re.compile("[%s]" % "".join("%s-%s" % (chr(a), chr(b)) for a, b in
                                  [(0x3000, 0x303F), (0x3400, 0x9FFF), (0xF900, 0xFAFF), (0xFF00, 0xFFEF)]))
# An element marked as written in some language, with none inside: its name, the language and its content
MARKED = re.compile(r"<(\w+)\b[^>]*?\blang=\"([^\"]*)\"[^>]*>((?:(?!\blang=\").)*?)</\1>", re.S)
LANG_ATTRIBUTE = re.compile(r"\blang=\"([^\"]*)\"")

STYLE_TAG = re.compile(r'<link rel="stylesheet" href="assets/([\w.-]+\.css)">')
SCRIPT_TAG = re.compile(r'<script src="assets/([\w.-]+\.js)"></script>')
NOTICE = "<!-- Built by site/build.py from site/src/. Edit the source, not this file. -->\n"
# Cloudflare Web Analytics, before </body> of each page of PAGES in each language: not of the single-file versions,
# which are read offline, of the pages that only lead elsewhere, or of the web viewer. The token names the site; it is
# not a secret.
BEACON = ("<!-- Cloudflare Web Analytics --><script type='module' src='https://static.cloudflareinsights.com/beacon.min.js' "
          "data-cf-beacon='{\"token\": \"3bf33d274933451cb7da368d04902cdb\"}'></script><!-- End Cloudflare Web Analytics -->")

# The desktop viewer's releases: a tag viewer-vX.Y.Z and a GitHub release of that name with the files
# the page of the tools links to (.github/workflows/viewer-release.yml makes them).
VIEWER_TAG = re.compile(r"viewer-v(\d+)\.(\d+)\.(\d+)")
VERSION = re.compile(r"\d+\.\d+\.\d+")
# The parts of a page kept with a release of the desktop viewer, or without one, and the fields
# filled in from the release.
RELEASE = re.compile(r"<!--((?:no-)?(?:(?:linux|macos|packages|local|local-packages|vscode|serve)-)?release)-->(.*?)<!--/\1-->", re.S)
RELEASE_MARK = re.compile(r"<!--/?(?:no-)?(?:(?:linux|macos|packages|local|local-packages|vscode|serve)-)?release-->")
FIELD = re.compile(r"\{\{(viewer-[a-z-]+)\}\}")
FIELDS = ("viewer-version", "viewer-tag")
TIMELINE = "{{timeline}}"
TIMELINE_FULL = "{{timeline-full}}"
# translation.html: the report of scripts/i18n/status.py, how far each language is (decision 0015)
TRANSLATION_STATUS = "{{translation-status}}"
# glossary.html: the language's glossary, i18n/<lang>/glossary.json (decision 0016); in English, the list of them
GLOSSARY = "{{glossary}}"
PLAIN_ANALOG_BASE = "https://plain-analog.github.io/"
PLAIN_ANALOG_BADGE = "{{plain-analog-badge}}"
PLAIN_ANALOG_PILL = "{{plain-analog-pill}}"
PLAIN_ANALOG_HERO_BADGE = "{{plain-analog-hero-badge}}"
PLAIN_ANALOG_DT = "{{plain-analog-dt}}"
GLOSSARY_KINDS = (("rnl", "Terms of RNL"), ("circuit", "Circuit design"), ("command", "Commands and labels"),
                  ("general", "General words"))
# The homepage shows this many of the latest published entries; timeline.html has all of them.
HOME_ENTRIES = 3
# Release dates are modern Asia/Shanghai dates (UTC+08:00, without DST).
SHANGHAI = timezone(timedelta(hours=8))
RELEASE_VERSION = r"\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?"
TIMELINE_TAG = re.compile(rf"(?:(viewer|core)-v({RELEASE_VERSION})|spec-(\d+\.\d+)-r(\d+))")
SUMMARY = re.compile(r"<!--\s*timeline-summary\s*\n(.*?)-->", re.S)


class BuildError(Exception):
    pass


def git_text(*args):
    try:
        return subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True,
                              encoding="utf-8", check=True).stdout
    except (OSError, subprocess.CalledProcessError):
        return None


def timeline_tags():
    """Annotated tag creation times, or commit times for lightweight tags; no network access."""
    listed = git_text("for-each-ref", "--format=%(refname:short)%00%(creatordate:iso8601-strict)", "refs/tags")
    return [{"tag": tag, "date": stamp} for tag, stamp in
            (line.split("\0", 1) for line in (listed or "").splitlines()) if TIMELINE_TAG.fullmatch(tag)]


def timeline_date(value):
    try:
        if len(value) == 10:
            return datetime.combine(date.fromisoformat(value), datetime.min.time(), SHANGHAI)
        stamp = datetime.fromisoformat(value.replace("Z", "+00:00"))
        if stamp.tzinfo is None:
            raise ValueError("timestamp needs a timezone")
        return stamp.astimezone(SHANGHAI)
    except (ValueError, TypeError) as error:
        raise BuildError(f"Invalid timeline date {value!r}: {error}") from error


def localized_values(value, label):
    try:
        english = I18N.text(value, I18N.default)
    except ValueError as error:
        raise BuildError(f"{label}: {error}") from error
    if not english.strip():
        raise BuildError(f"{label} needs a nonempty English source")
    return value


def release_summary(tag):
    """Prefer the tagged notes; old tags can be backfilled in the checkout without moving tags."""
    match = TIMELINE_TAG.fullmatch(tag)
    line, version, _, _ = match.groups()
    candidates = []
    if line:
        path = (f"apps/desktop/release-notes/{version}.md" if line == "viewer"
                else f"release-notes/core/{version}.md")
        candidates.append(git_text("show", f"{tag}:{path}") or "")
        if (ROOT / path).is_file():
            candidates.append((ROOT / path).read_text(encoding="utf-8"))
    # Standard releases already take their notes from the annotated tag's message.
    candidates.append(git_text("for-each-ref", "--format=%(contents)", f"refs/tags/{tag}") or "")
    for notes in candidates:
        blocks = SUMMARY.findall(notes)
        if len(blocks) > 1:
            raise BuildError(f"{tag}: more than one timeline-summary block")
        if not blocks:
            continue
        try:
            summary = localized_values(json.loads(blocks[0]), f"{tag} timeline-summary")
        except ValueError as error:
            raise BuildError(f"{tag}: invalid timeline-summary JSON: {error}") from error
        if any("\n" in text or "\r" in text for text in summary.values()):
            raise BuildError(f"{tag}: timeline-summary must be one paragraph per language")
        return summary
    raise BuildError(f"{tag}: missing English timeline-summary in release notes; see release-notes/README.md")


def timeline_events(data, tags, summary=release_summary):
    """Manual milestones override matching tags; sort by Shanghai time, with one latest item."""
    events = []
    claimed = set()
    ids = set()
    for original in data["milestones"]:
        event = dict(original)
        key = event["id"]
        if key in ids:
            raise BuildError(f"Duplicate timeline id: {key}")
        ids.add(key)
        for tag in event.get("tags", []):
            if tag in claimed:
                raise BuildError(f"Timeline tag appears in more than one manual milestone: {tag}")
            claimed.add(tag)
        events.append(event)
    for release_tag in tags:
        tag = release_tag["tag"]
        if tag in claimed:
            continue
        match = TIMELINE_TAG.fullmatch(tag)
        if not match:
            continue
        line, version, series, revision = match.groups()
        if line == "viewer":
            title = {code: I18N.message(code, "timeline_viewer", version=version) for code in CODES}
        elif line == "core":
            title = {code: I18N.message(code, "timeline_core", version=version) for code in CODES}
        else:
            title = {code: I18N.message(code, "timeline_spec", series=series, revision=revision) for code in CODES}
        events.append({"id": tag, "date": release_tag["date"], "title": title,
                       "summary": summary(tag), "url": f"https://github.com/rich-netlist/rnl/releases/tag/{tag}"})
    for event in events:
        event["stamp"] = timeline_date(event["date"])
        localized_values(event["title"], f"{event['id']} title")
        localized_values(event.get("summary", event.get("description")), f"{event['id']} summary/description")
        if event.get("start_date") and timeline_date(event["start_date"]) > event["stamp"]:
            raise BuildError(f"{event['id']}: timeline date range is reversed")
    return sorted(events, key=lambda event: (event["stamp"], event["id"]))


def translations_beside(value, path):
    """The places in `value`, the data of a timeline, of the dictionaries with a translation beside their English."""
    if isinstance(value, dict):
        if isinstance(value.get(I18N.default), str):
            return [path] if set(value) - {I18N.default} else []
        return [found for key, v in value.items() for found in translations_beside(v, f"{path}.{key}")]
    if isinstance(value, list):
        return [found for i, v in enumerate(value)
                for found in translations_beside(v, f"{path}[{v.get('id', i) if isinstance(v, dict) else i}]")]
    return []


def timeline_html(data=None, tags=None, full=False):
    """The rows of the timeline: for the homepage, its latest published entries, a link to the full timeline and
    what comes next; for timeline.html (`full`), every published entry, the latest first."""
    if data is None:
        try:
            data = json.loads((SRC / "timeline.json").read_text(encoding="utf-8"))
        except (OSError, ValueError) as error:
            raise BuildError(f"src/timeline.json: {error}") from error
        beside = translations_beside(data, "src/timeline.json")
        if beside:
            raise BuildError("\n".join(f"{where}: a translation written beside the English: translations go into "
                                       f"i18n/<lang>/site/timeline.json.json, keyed by the English" for where in beside))
    events = timeline_events(data, timeline_tags() if tags is None else tags)
    if not events:
        raise BuildError("The timeline has no published milestones")

    def localized(values, html=False):
        # translations of the timeline's texts, its milestones' and the releases' summaries, are in the
        # catalog of timeline.json (decision 0015); released notes may still carry their own
        return I18N.markup(I18N.with_catalog(values, "timeline.json"), html)

    def link(event):
        url = event.get("url")
        if not url:
            return ""
        if re.search(r'[\s<>"\']', url) or re.match(r"(?:[a-z][a-z0-9+.-]*:|//)", url, re.I) and not url.startswith("https://"):
            raise BuildError(f"{event['id']}: unsafe timeline URL {url!r}")
        labels = localized_values(event.get("link_label", {code: I18N.message(code, "timeline_notes") for code in CODES}), "timeline link label")
        return f' <a href="{escape(url, quote=True)}">{localized(labels)}</a>'

    rows = []
    shown = events if full else events[-HOME_ENTRIES:]
    for event in shown:
        day = event["stamp"].date().isoformat()
        if event.get("start_date"):
            start = timeline_date(event["start_date"]).date().isoformat()
            day = localized({code: I18N.message(code, "timeline_range", start=start, end=day) for code in CODES})
        current = ' class="now"' if event is events[-1] else ""
        # Handwritten descriptions retain their reviewed inline links/code. Release summaries are plain text.
        description = localized(event.get("summary", event.get("description")), html="summary" not in event)
        rows.append(f'        <li{current}><time>{day}</time><b>{localized(event["title"])}</b>'
                    f'<p>{description}{link(event)}</p></li>')
    if full:
        return "\n".join(reversed(rows))
    if len(shown) < len(events):
        rows.append('        <li class="tl-more"><a href="timeline.html">'
                    + localized({code: I18N.message(code, "timeline_all") for code in CODES}) + '</a></li>')
    if data.get("next"):
        # the "Next" row heads the planned items; with none planned there is no such row
        rows.append('        <li class="tl-sep">' + localized({code: I18N.message(code, "timeline_next") for code in CODES}) + '</li>')
    for event in data.get("next", []):
        title = localized(localized_values(event["title"], "next milestone title"))
        description = localized(localized_values(event["description"], "next milestone description"), html=True)
        rows.append(f'        <li class="next"><b>{title}</b><p>{description}</p></li>')
    return "\n".join(rows)


def line_of(text, pos):
    return text.count("\n", 0, pos) + 1


def blank(m):
    return re.sub(r"[^\n]", " ", m.group(0))


def check_groups(text, name):
    return I18N.errors(text, name)


def check_release(text, name):
    """Report the marks of release blocks that are not part of a block, blocks inside blocks, and
    fields that are unknown or outside a <!--release--> block, where there is no release to give them."""
    errors = []
    for m in RELEASE.finditer(text):
        inner = RELEASE_MARK.search(m.group(2))
        if inner:
            errors.append("%s:%d: %s inside a release block" % (name, line_of(text, m.start(2) + inner.start()), inner.group(0)))
    outside = RELEASE.sub(blank, text)
    for m in RELEASE_MARK.finditer(outside):
        errors.append("%s:%d: %s is not part of a release block" % (name, line_of(outside, m.start()), m.group(0)))
    for m in FIELD.finditer(text):
        if m.group(1) == "viewer-tour":
            continue
        if m.group(1) not in FIELDS:
            errors.append("%s:%d: {{%s}} is not a field; the fields are %s"
                          % (name, line_of(text, m.start()), m.group(1), ", ".join("{{%s}}" % f for f in FIELDS)))
    kept = RELEASE.sub(lambda m: blank(m) if m.group(1) in ("release", "linux-release", "macos-release", "packages-release",
                                                             "local-release", "local-packages-release", "vscode-release",
                                                             "serve-release") else m.group(0), text)
    for m in FIELD.finditer(kept):
        if m.group(1) == "viewer-tour":
            continue
        errors.append("%s:%d: {{%s}} outside a <!--release--> block" % (name, line_of(kept, m.start()), m.group(1)))
    return errors


def release(text, version, linux=False, macos=False, packages=False, local=False, local_packages=False,
            vscode=False, serve=False):
    """Keep the release blocks that apply to `version`, None for no release, with the fields filled in."""
    with_release = version is not None
    local = with_release and linux and local
    local_packages = local and local_packages
    enabled = {"release": with_release, "no-release": not with_release,
               "linux-release": with_release and linux, "no-linux-release": not (with_release and linux),
               "macos-release": with_release and macos, "no-macos-release": not (with_release and macos),
               "packages-release": with_release and packages, "no-packages-release": not (with_release and packages),
               "local-release": local, "no-local-release": not local,
               "local-packages-release": local_packages, "no-local-packages-release": not local_packages,
               "vscode-release": with_release and vscode, "no-vscode-release": not (with_release and vscode),
               "serve-release": with_release and serve, "no-serve-release": not (with_release and serve)}
    text = RELEASE.sub(lambda m: m.group(2) if enabled[m.group(1)] else "", text)
    if not with_release:
        return text
    values = {"viewer-version": version, "viewer-tag": "viewer-v" + version}
    return FIELD.sub(lambda m: values[m.group(1)], text)


def newest_viewer_release():
    """The version of the desktop viewer's newest release, such as "0.1.0", from the tags of the
    repository; None when it has no tag viewer-vX.Y.Z, or git cannot tell."""
    try:
        listed = subprocess.run(["git", "tag", "--list", "viewer-v*"], cwd=ROOT, capture_output=True, text=True, check=True)
    except (OSError, subprocess.CalledProcessError):
        return None
    versions = [tuple(int(n) for n in m.groups()) for m in map(VIEWER_TAG.fullmatch, listed.stdout.split()) if m]
    return "%d.%d.%d" % max(versions) if versions else None


@lru_cache(maxsize=None)
def translation_survey(online=False):
    """scripts/i18n/status.py's survey of the repository, once a build: (its module, project, surfaces)."""
    spec = importlib.util.spec_from_file_location("i18n_status", ROOT / "scripts/i18n/status.py")
    status = sys.modules[spec.name] = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(status)
    project = status.Project(ROOT, online=online)
    return status, project, status.survey(project)


def translation_status_html(online=False):
    """The report of translation.html: a table of the surfaces counted, a column for each language but
    English, and the surfaces that are not counted, with why. In English, as its texts are, in every
    language: titles and notes come from i18n/surfaces.json."""
    status, project, surfaces = translation_survey(online)
    langs = project.languages
    def name(code):
        # its English name, where the registry gives one, and its own, marked with its language
        own = f'<span lang="{I18N.locales[code]["html_lang"]}">{escape(I18N.locales[code]["name"])}</span>'
        english = I18N.english_name(code)
        return own if english == I18N.locales[code]["name"] else f"{escape(english)} {own}"
    head = "".join(f'<th scope="col">{name(code)}<small>{escape(project.state(code))}</small></th>' for code in langs)

    def cell(surface, code):
        st = surface.langs.get(code)
        if not surface.checked:
            return '<td class="ts-none">not read here</td>'
        if st is None:
            return '<td class="ts-none">—</td>'
        share = st.done / surface.total if surface.total else 1
        stale = f'<small class="ts-stale">{st.stale} stale</small>' if st.stale else ""
        return (f'<td><span class="ts-count">{st.done} / {surface.total}</span>{stale}'
                f'<span class="ts-bar" aria-hidden="true"><i style="width:{share * 100:.0f}%"></i></span></td>')
    rows = "".join(f'<tr><th scope="row">{escape(s.title)}<small><code>{escape(s.id)}</code>, '
                   f'{escape(status.UNITS[s.kind])}s</small></th>{"".join(cell(s, code) for code in langs)}</tr>'
                   for s in surfaces if s.kind in status.UNITS)
    sentence = lambda note: note if note.endswith((".", "!", "?")) else note + "."
    others = "".join(f'<li><b>{escape(s.title)}</b>: {escape(" ".join(sentence(n) for n in s.notes if n))}</li>'
                     for s in surfaces if s.kind not in status.UNITS)
    errors = project.errors + [e for s in surfaces for e in s.errors]
    problems = (f'<p class="note ts-errors">Format errors: {escape("; ".join(errors))}</p>' if errors else "")
    return (f'<div class="ts-report" lang="en">{problems}\n'
            f'<div class="matrix-wrap"><table class="matrix ts-table"><thead><tr><th scope="col">Surface</th>{head}</tr></thead>'
            f'<tbody>{rows}</tbody></table></div>\n'
            f'<h3>Not counted</h3>\n<ul class="ts-others">{others}</ul></div>')


def glossary_html(code):
    """The table of glossary.html in one language: its glossary's terms by kind, the English term first; in
    English, the languages that have a glossary. The headings and notes are in English, as the glossary's
    notes are; the renderings are marked with their language."""
    if code == I18N.default:
        rows = []
        for other in CODES:
            path = ROOT / "i18n" / other / "glossary.json"
            if other == I18N.default or not path.is_file():
                continue
            data = json.loads(path.read_text(encoding="utf-8"))
            own = f'<span lang="{I18N.locales[other]["html_lang"]}">{escape(I18N.locales[other]["name"])}</span>'
            # its English name, where the registry gives one, and its own, marked with its language
            english = I18N.english_name(other)
            name = own if english == I18N.locales[other]["name"] else f"{escape(english)} {own}"
            draft = " · draft" if data.get("draft") else ""
            rows.append(f'<li><a href="../{other}/glossary.html">{name}</a>'
                        f' <small>{len(data["terms"])} terms{draft}</small></li>')
        return (f'<div class="gs-report" lang="en"><p class="lead">Each language’s glossary gives, for every English term, '
                f'its rendering, the variants it does not use and a note.</p>\n<ul class="gs-languages">{"".join(rows)}</ul></div>')
    path = ROOT / "i18n" / code / "glossary.json"
    if not path.is_file():
        return '<div class="gs-report" lang="en"><p class="lead">This language has no glossary yet.</p></div>'
    data = json.loads(path.read_text(encoding="utf-8"))
    lang = I18N.locales[code]["html_lang"]
    draft = ('<p class="note">A first draft, taken from the translations as they are; not yet reviewed.</p>'
             if data.get("draft") else "")
    parts = []
    for kind, title in GLOSSARY_KINDS:
        terms = [t for t in data["terms"] if t.get("kind") == kind]
        if not terms:
            continue
        comma = "、" if lang.startswith("zh") or lang.startswith("ja") else ", "

        def row(t):
            sense = f'<small>{escape(t["sense"])}</small>' if t.get("sense") else ""
            return (f'<tr><th scope="row">{escape(t["en"])}{sense}</th><td lang="{lang}" class="gs-term">{escape(t["term"])}</td>'
                    f'<td lang="{lang}" class="gs-avoid">{escape(comma.join(t.get("avoid", [])))}</td>'
                    f'<td>{escape(t.get("note", ""))}</td></tr>')
        rows = "".join(row(t) for t in terms)
        parts.append(f'<h3>{escape(title)} <small>{len(terms)}</small></h3>\n<div class="matrix-wrap"><table class="matrix gs-table">'
                     f'<thead><tr><th scope="col">English</th><th scope="col">Here</th><th scope="col">Not used</th>'
                     f'<th scope="col">Note</th></tr></thead><tbody>{rows}</tbody></table></div>')
    return f'<div class="gs-report" lang="en">{draft}\n' + "\n".join(parts) + '</div>'


def has_linux_release(version):
    """Only link Linux files when the selected tag includes the Linux bundle configuration.
    Earlier Windows-only tags must keep working even after this site change is deployed."""
    if version is None:
        return False
    try:
        config = subprocess.run(
            ["git", "show", f"viewer-v{version}:apps/desktop/tauri.linux.conf.json"],
            cwd=ROOT, capture_output=True, text=True, check=True)
        return set(json.loads(config.stdout)["bundle"]["targets"]) >= {"appimage", "deb"}
    except (OSError, subprocess.CalledProcessError, ValueError, KeyError, TypeError):
        return False


def has_macos_release(version):
    """Older tags must not acquire links to Mac artifacts that were never built."""
    if version is None:
        return False
    try:
        config = subprocess.run(
            ["git", "show", f"viewer-v{version}:apps/desktop/tauri.macos.conf.json"],
            cwd=ROOT, capture_output=True, text=True, check=True)
        return set(json.loads(config.stdout)["bundle"]["targets"]) >= {"app", "dmg"}
    except (OSError, subprocess.CalledProcessError, ValueError, KeyError, TypeError):
        return False


def has_packages_release(version):
    """Older tags must not acquire links to the files with the public packages that were never built: only a
    tag that has scripts/bundle_packages.py, which fetches them for the release, has them."""
    if version is None:
        return False
    try:
        subprocess.run(["git", "cat-file", "-e", f"viewer-v{version}:scripts/bundle_packages.py"],
                       cwd=ROOT, capture_output=True, check=True)
        return True
    except (OSError, subprocess.CalledProcessError):
        return False


def has_local_release(version):
    """Older tags must not acquire links to the local viewer for older Linux, which was never built for them: only a
    tag that has apps/local/ci/package.sh, which packs it for the release, has it."""
    if version is None:
        return False
    try:
        subprocess.run(["git", "cat-file", "-e", f"viewer-v{version}:apps/local/ci/package.sh"],
                       cwd=ROOT, capture_output=True, check=True)
        return True
    except (OSError, subprocess.CalledProcessError):
        return False


def has_local_packages_release(version):
    """Older tags must not acquire a link to the local viewer with the public packages, which was never built for
    them: only a tag whose apps/local/ci/package.sh makes rnl-viewer-local-VERSION-linux-x86_64-with-packages.tar.gz
    has it (the plain archive and the one with Firefox came first)."""
    if version is None:
        return False
    try:
        script = subprocess.run(["git", "show", f"viewer-v{version}:apps/local/ci/package.sh"],
                                cwd=ROOT, capture_output=True, text=True, check=True)
        return "-with-packages.tar.gz" in script.stdout
    except (OSError, subprocess.CalledProcessError):
        return False


def has_vscode_release(version):
    """Older tags must not acquire a link to the VS Code extension, which was never built for them: only a tag
    that has apps/vscode/package.json and whose viewer-release workflow packages the VSIX has it."""
    if version is None:
        return False
    try:
        subprocess.run(["git", "cat-file", "-e", f"viewer-v{version}:apps/vscode/package.json"],
                       cwd=ROOT, capture_output=True, check=True)
        workflow = subprocess.run(["git", "show", f"viewer-v{version}:.github/workflows/viewer-release.yml"],
                                  cwd=ROOT, capture_output=True, text=True, check=True)
        return "-vscode.vsix" in workflow.stdout
    except (OSError, subprocess.CalledProcessError):
        return False


def has_serve_release(version):
    """Older tags must not advertise desktop serve mode, which was added after 0.6.4: only a tag that has
    apps/desktop/src/serve.rs has it."""
    if version is None:
        return False
    try:
        subprocess.run(["git", "cat-file", "-e", f"viewer-v{version}:apps/desktop/src/serve.rs"],
                       cwd=ROOT, capture_output=True, check=True)
        return True
    except (OSError, subprocess.CalledProcessError):
        return False


def localize(text, index):
    return I18N.localize(text, CODES[index])


def check_leaks(text, name, code):
    """A page in one language has no content marked as written in another, apart from the names of the
    languages, and an English page no Chinese characters: the content for one language only must be in
    its blocks (scripts/site_i18n.py)."""
    names = {locale["html_lang"]: locale["name"] for locale in I18N.locales.values()}

    def language_name(m):
        return m.group(2) in names and re.sub(r"<[^>]*>|✓", "", m.group(3)).strip() == names[m.group(2)]
    masked = MARKED.sub(lambda m: blank(m) if language_name(m) else m.group(0), text)
    lines = masked.split("\n")
    errors = []
    if name.split(" ")[0].endswith(".html"):
        allowed = {I18N.locales[code]["html_lang"], I18N.locales[I18N.default]["html_lang"]}
        for m in LANG_ATTRIBUTE.finditer(masked):
            if m.group(1) in names and m.group(1) not in allowed:
                n = line_of(masked, m.start())
                errors.append("%s:%d: content marked lang=\"%s\" on a page in another language: %s"
                              % (name, n, m.group(1), lines[n - 1].strip()[:100]))
    if code == I18N.default:
        bad = sorted({line_of(masked, m.start()) for m in CJK.finditer(masked)})
        errors += ["%s:%d: Chinese text on an English page: %s" % (name, n, lines[n - 1].strip()[:100]) for n in bad]
    return errors


def sources():
    files = {page: (SRC / page).read_text(encoding="utf-8") for page in PAGES}
    for path in sorted((SRC / "assets").iterdir()):
        if path.suffix in (".css", ".js"):
            files["assets/" + path.name] = path.read_text(encoding="utf-8")
    return files


def examples():
    if not EXAMPLES.is_dir():
        return {}
    return {path.name: path.read_text(encoding="utf-8")
            for path in sorted(EXAMPLES.iterdir()) if path.suffix == ".sp"}


SAMPLES_SITE = re.compile(r"(?:samples/site/|')(ota5t[\w.-]*\.sp)")
COUNTS = re.compile(r"(\d+) errors?, (\d+) violations?, (\d+) warnings?, (\d+) hints?")


def viewer_tour(code):
    """The viewer tour sample filename for locale `code`: viewer-tour.sp for English, viewer-tour.<code>.sp for others."""
    return "viewer-tour.sp" if code == I18N.default else f"viewer-tour.{code}.sp"


def check_examples(files, ex):
    """Check that every samples/site/<name>.sp referenced in src/ exists in site/examples/ (and every
    samples/site/cases/<name> in site/examples/cases/, expanding {{viewer-tour}} for every locale), and that the
    5T OTA netlist excerpts in src/assets/scenes.js, and the example's in src/assets/ota.js, stay in step with them."""
    errors = []
    linked = {m.group(1) for text in files.values() for m in SAMPLES_SITE.finditer(text)}
    linked |= set(re.findall(r'"file": "(ota5t[\w.-]*\.sp)"', files.get("assets/ota-looks.js", "")))
    have = set(ex)
    for name in sorted(linked - have):
        errors.append("src/: references samples/site/%s, which is not in site/examples/" % name)
    for name in sorted(have - linked):
        errors.append("examples/%s: not referenced in src/" % name)
    cases = set()
    for text in files.values():
        for m in re.finditer(r"samples/site/cases/(\{\{viewer-tour\}\}|[\w.-]+\.sp)", text):
            name = m.group(1)
            if name == "{{viewer-tour}}":
                cases.update(viewer_tour(code) for code in CODES)
            else:
                cases.add(name)
    for name in sorted(cases):
        if not (EXAMPLES / "cases" / name).is_file():
            errors.append("src/: references samples/site/cases/%s, which is not in site/examples/cases/" % name)
    scenes = files.get("assets/scenes.js", "")
    if not scenes or not ex:
        return errors

    def block(pattern):
        m = re.search(pattern, scenes, re.S)
        if not m:
            errors.append("src/assets/scenes.js: missing %s" % pattern)
            return ""
        return m.group(1)

    for bare, en in re.findall(r"u\d+:\s*\['([^']+)',\s*'([^']+)'\]", block(r"var U = \{(.*?)\n  \};")):
        if "ota5t-edits.sp" in ex and bare not in ex["ota5t-edits.sp"]:
            errors.append("examples/ota5t-edits.sp: missing %r from U in src/assets/scenes.js" % bare)
        for target in ("ota5t.sp",):
            if target in ex and en not in ex[target]:
                errors.append("examples/%s: missing %r from U in src/assets/scenes.js" % (target, en))
    for zh in re.findall(r"u\d+:\s*'([^']+)'", block(r"var UZ = \{(.*?)\n  \};")):
        if "ota5t-zh.sp" in ex and zh not in ex["ota5t-zh.sp"]:
            errors.append("examples/ota5t-zh.sp: missing %r from UZ in src/assets/scenes.js" % zh)
    for line in re.findall(r"add\('(?:[hm]\d+|end)',\s*'([^']+)'", scenes):
        for target in ("ota5t.sp", "ota5t-zh.sp", "ota5t-edits.sp", "ota5t_tb.sp"):
            if target in ex and line not in ex[target]:
                errors.append("examples/%s: missing %r from otaCode in src/assets/scenes.js" % (target, line))
    for line, rest in re.findall(r"\{\s*t:\s*'([^']+)'([^}]*)\}", block(r"var E5_LINES = \[(.*?)\n  \];")):
        if "fold:" in rest:
            continue   # stands for the lines of the solver's record that the page leaves out
        needle = line.lstrip("* ").strip() if "is-err" in rest else line.rstrip(";")
        if "ota5t-edits.sp" in ex and needle not in ex["ota5t-edits.sp"]:
            errors.append("examples/ota5t-edits.sp: missing %r from E5_LINES in src/assets/scenes.js" % needle)
    for line in re.findall(r"\{\s*t:\s*'([^']+)'", block(r"var E2_LINES = \[(.*?)\n  \];")):
        if I18N.tag.search(line):
            continue
        if "ota5t_tb.sp" in ex and line not in ex["ota5t_tb.sp"]:
            errors.append("examples/ota5t_tb.sp: missing %r from E2_LINES in src/assets/scenes.js" % line)
    return errors + check_ota(files, ex) + check_sim(files, ex)


OTA_FILES = {"bare": "ota5t-review-bare.sp", "en": "ota5t-review.sp", "zh": "ota5t-review-zh.sp", "eda": "ota5t-review-eda.sp"}
GENERATED = re.compile(r'^\* @RNL\(type="generated".*?(?:\{\}\n|\n\* \}\n)', re.M | re.S)


def strip_generated(text):
    """The text of a file without the records of the solver (type="generated")."""
    return GENERATED.sub("", text)


def check_ota(files, ex):
    """The OTA of the introduction: the lines in src/assets/ota.js are those of the four files
    examples/ota5t-review*.sp (the notation, the English sentences, the Chinese ones, and the English file with the two
    public packages), but for the records of the solver, which src/assets/ota-looks.js holds as the core reads them from
    the present text of each file, with the core's drawings of the standard and the package files."""
    script = files.get("assets/ota.js", "")
    if not script or any(name not in ex for name in OTA_FILES.values()):
        return []
    errors = []
    bare, en, zh, eda = (ex[OTA_FILES[k]] for k in ("bare", "en", "zh", "eda"))
    looks = files.get("assets/ota-looks.js", "")
    m = re.search(r"window\.RNLOtaLooks = (.*);\s*$", looks, re.S)
    data = json.loads(m.group(1)) if m else {}
    records = {}
    for name in OTA_FILES.values():
        rec = data.get("records", {}).get(name)
        if not rec or not hashlib.sha256(ex[name].encode("utf-8")).hexdigest().startswith(rec.get("sha256", "-")):
            errors.append("src/assets/ota-looks.js: the records of the solver are not those of the present examples/%s; "
                          "run node site/render-examples.mjs" % name)
            records[name] = set()
        else:
            records[name] = {line for block in rec["blocks"] for line in block}

    def block(pattern):
        m = re.search(pattern, script, re.S)
        if not m:
            errors.append("src/assets/ota.js: missing %s" % pattern)
            return ""
        return m.group(1)

    for key, notation, sentence in re.findall(r"(\w+):\s*\['([^']+)',\s*'([^']+)'\]", block(r"var T = \{(.*?)\n  \};")):
        for name, text, want in (("ota5t-review-bare.sp", bare, notation), ("ota5t-review.sp", en, sentence)):
            if want not in text:
                errors.append("examples/%s: missing %r from T[%s] in src/assets/ota.js" % (name, want, key))
    for key, text in re.findall(r"(\w+):\s*'([^']+)'", block(r"TZ = \{(.*?)\n  \};")):
        if text not in zh:
            errors.append("examples/ota5t-review-zh.sp: missing %r from TZ[%s] in src/assets/ota.js" % (text, key))
    # the fixed lines of the file are the same in the four files (except the Chinese alias line, which belongs only to
    # ota5t-review-zh.sp), and every line of a file is in the script
    fixed = re.findall(r"add\('\w+', '([^']+)'", script)
    fixed += [text for _, text in re.findall(r"dev\('(\w+)', '([^']+)'\)", script)]
    zh_only = [line for line in fixed if "@USE-ALIASES(" in line]
    fixed = [line for line in fixed if "@USE-ALIASES(" not in line]
    for line in fixed:
        for name in OTA_FILES.values():
            if line not in ex[name].split("\n"):
                errors.append("examples/%s: missing the line %r of src/assets/ota.js" % (name, line))
    for line in zh_only:
        if line not in ex["ota5t-review-zh.sp"].split("\n"):
            errors.append("examples/ota5t-review-zh.sp: missing the line %r of src/assets/ota.js" % line)
    statements = {t for pair in re.findall(r"\w+:\s*\['([^']+)',\s*'([^']+)'\]", block(r"var T = \{(.*?)\n  \};")) for t in pair}
    statements |= set(re.findall(r"\w+:\s*'([^']+)'", block(r"TZ = \{(.*?)\n  \};")))
    for name, text in (("ota5t-review-bare.sp", bare), ("ota5t-review.sp", en), ("ota5t-review-zh.sp", zh)):
        allowed = set(fixed) | (set(zh_only) if name == "ota5t-review-zh.sp" else set())
        for line in text.split("\n"):
            if not line.strip() or line in records[name]:
                continue
            if line not in allowed and not (line.startswith("*   ") and line[4:] in statements):
                errors.append("examples/%s: the line %r is not among the lines of src/assets/ota.js" % (name, line))
    # the same file with the two public packages, and the core's drawings of the two, which say which file they are of
    header = (
        '* @RNL(type="header") {\n'
        '*   @VERSION("0.4");\n'
        '*   @USE-PACKAGE(name="rnl-std-all", version="0.4");\n'
        '* }'
    )
    packages = (
        '*   @USE-PACKAGE(name="eda-symbol", version="0.2");',
        '*   @USE-PACKAGE(name="eda-style", version="0.2");',
    )
    # each file is solved on its own: the packages draw other symbols, so the record of the solver differs
    eda_header = header.replace("\n* }", "\n" + "\n".join(packages) + "\n* }")
    if strip_generated(eda) != strip_generated(en).replace(header, eda_header):
        errors.append("examples/ota5t-review-eda.sp: is not examples/ota5t-review.sp with the USE-PACKAGE lines of eda-symbol and eda-style in its header")
    if any(line not in script for line in packages):
        errors.append("src/assets/ota.js: PACKAGES is not the USE-PACKAGE lines of examples/ota5t-review-eda.sp")
    for look, name in (("standard", "ota5t-review.sp"), ("eda", "ota5t-review-eda.sp"), ("plain", "ota5t-plain.sp"),
                       ("edits", "ota5t-edits.sp")):
        if name not in ex:
            errors.append("examples/%s: missing, the %s look of src/assets/ota-looks.js is drawn from it" % (name, look))
            continue
        m = re.search(r'"%s": \{\s*"file": "([^"]+)",\s*"sha256": "([0-9a-f]+)"' % look, looks)
        want = hashlib.sha256(ex[name].encode("utf-8")).hexdigest()
        if not m or m.group(1) != name or not want.startswith(m.group(2)):
            errors.append("src/assets/ota-looks.js: the %s look is not drawn from the present examples/%s; run node site/render-examples.mjs" % (look, name))
    return errors


LOGO_FILES = ("rnl-wordmark.svg", "rnl-wordmark-dark.svg")


def check_logo(root=ROOT):
    """The logo of the homepage (site/render-logo.py) is the one drawn from the present brand/rnl-logo.sp and the caption
    that apps/web/build.mjs gives the viewer's interactive logo: its SVGs carry a hash of both."""
    want = inputs_hash(root)
    errors = []
    for name in LOGO_FILES:
        path = Path(root) / "site" / "src" / "assets" / "brand" / name
        m = re.search(r"sources sha256 ([0-9a-f]+)\)", path.read_text(encoding="utf-8")) if path.is_file() else None
        if not m or m.group(1) != want:
            errors.append("src/assets/brand/%s: not drawn from the present brand/rnl-logo.sp and the caption of apps/web/build.mjs; "
                          "run python site/render-logo.py" % name)
    return errors


SIM = HERE / "sim" / "ota5t-review-tb.sp"


def check_sim(files, ex):
    """The simulation beside the example: site/sim/ota5t-review-tb.sp is the example file with a testbench, and the
    result in src/assets/ota-sim.js (a Spectre run, site/sim/make-result.py; Spectre is not in CI) is that of the present
    testbench. The hash covers only the circuit lines of the testbench, the lines that are not empty and do not start with
    "*": the RNL records are comments to the simulator, so a new drawing does not change the result."""
    result = files.get("assets/ota-sim.js", "")
    if not SIM.is_file() or "ota5t-review.sp" not in ex or not result:
        return []
    errors = []
    tb = SIM.read_text(encoding="utf-8").replace("\r\n", "\n")
    lines = ex["ota5t-review.sp"].split("\n")
    if lines[-2:] != [".end", ""] or not tb.startswith("\n".join(lines[:-2]) + "\n"):
        errors.append("site/sim/ota5t-review-tb.sp: does not start with the lines of examples/ota5t-review.sp (without .end)")
    m = re.search(r'"sha256":"([0-9a-f]+)"', result)
    circuit = "\n".join(line for line in tb.split("\n") if line.strip() and not line.startswith("*"))
    if not m or not hashlib.sha256(circuit.encode("utf-8")).hexdigest().startswith(m.group(1)):
        errors.append("src/assets/ota-sim.js: not the result of the circuit lines of the present site/sim/ota5t-review-tb.sp; "
                      "run the testbench and site/sim/make-result.py")
    return errors


def find_rnl(given):
    """The rnl command: --rnl, else $RNL, else the one cargo built here, else the one on PATH."""
    exe = ".exe" if os.name == "nt" else ""
    for cand in (given, os.environ.get("RNL"), ROOT / "target" / "debug" / ("rnl" + exe),
                 ROOT / "target" / "release" / ("rnl" + exe), shutil.which("rnl")):
        if cand and Path(cand).is_file():
            return Path(cand)
    raise BuildError("no rnl command: build it with `cargo build -p rnl-cli` or give --rnl PATH")


# Example 5 of the language page (glance.js, E5_DIAG in scenes.js) shows two statements in error on purpose: the ALIGN of
# the missing M9, which fails as a whole (two errors), and the PLACE of "2O". The viewer opens the same file.
MEANT_ERRORS = {"ota5t-edits.sp": ("RNL1121", "RNL3215", "RNL5000")}


def check_examples_rnl(rnl):
    """Check that every file in site/examples/ (*.sp, and cases/*.sp) passes `rnl check` with 0 errors, 0 violations
    and 0 warnings, but the errors MEANT_ERRORS lists, which it must find exactly; renders with `rnl render`, and that the record of the solver of each of its levels is up to date
    (`rnl view --status`: solved, or fixed for a level that has nothing to solve), so that the viewer shows what it
    shows and solving it again gives the same."""
    errors = []
    with tempfile.TemporaryDirectory() as tmp:
        for idx, path in enumerate(sorted(EXAMPLES.glob("*.sp")) + sorted(EXAMPLES.glob("cases/*.sp"))):
            rel = path.relative_to(HERE).as_posix()
            # a file that includes public packages (USE-PACKAGE) finds them in the locked copies
            # (python scripts/packages.py download)
            paths = []
            for name, version in re.findall(r'@USE-PACKAGE\(name="([\w-]+)", version="([\d.]+)"\)', path.read_text(encoding="utf-8")):
                if (ROOT / "libraries" / "standard" / version / (name + ".rnl")).is_file():
                    continue   # a package of the standard series, which the core carries
                folder = ROOT / ".rnl-packages" / name / version
                if not folder.is_dir():
                    errors.append("%s: the package %s %s is not in .rnl-packages/: run python scripts/packages.py download" % (rel, name, version))
                paths += ["--path", str(folder)]
            chk = subprocess.run([str(rnl), "check", str(path), *paths], capture_output=True, text=True, encoding="utf-8")
            m = COUNTS.search(chk.stdout)
            if not m:
                errors.append("%s: rnl check printed no summary:\n%s%s" % (rel, chk.stdout, chk.stderr))
                continue
            n_err, n_vio, n_warn = int(m.group(1)), int(m.group(2)), int(m.group(3))
            meant = MEANT_ERRORS.get(path.name)
            if meant:
                # the errors the page shows on purpose: exactly these, so that its count of them stays true
                codes = sorted(re.findall(r"^error \S+ (RNL\d+)", chk.stdout, re.M))
                if codes != sorted(meant):
                    errors.append("%s: rnl check finds the errors %s, but the page shows %s"
                                  % (rel, ", ".join(codes) or "none", ", ".join(sorted(meant))))
                n_err = 0
            if n_err or n_vio or n_warn:
                errors.append("%s: rnl check finds %d errors, %d violations and %d warnings:\n%s"
                              % (rel, n_err, n_vio, n_warn, "\n".join(
                                  l for l in chk.stdout.splitlines() if l.startswith(("error", "violation", "warning")))))
            view = subprocess.run([str(rnl), "view", str(path), "--status", "--no-svg", *paths],
                                  capture_output=True, text=True, encoding="utf-8")
            try:
                status = {lv.get("title"): lv.get("solve") for lv in json.loads(view.stdout)["levels"]}
            except (ValueError, KeyError):
                status = {None: "unread"}
            bad = {k: v for k, v in status.items() if v not in ("solved", "fixed")}
            if bad:
                errors.append("%s: the levels %s are not solved: solve the file again with rnl solve"
                              % (rel, ", ".join("%s (%s)" % kv for kv in sorted(bad.items(), key=str))))
            out_dir = Path(tmp) / str(idx)
            rnd = subprocess.run([str(rnl), "render", str(path), "--out", str(out_dir), *paths],
                                 capture_output=True, text=True, encoding="utf-8")
            if rnd.returncode != 0 or not list(out_dir.glob("*.svg")):
                errors.append("%s: rnl render failed:\n%s%s" % (rel, rnd.stdout, rnd.stderr))
    return errors


def check_inline_rnl(rnl):
    """Check every complete file the pages show (RNLScenes.files() in src/assets/scenes.js, read by
    inline-files.mjs) with `rnl check`: 0 errors, 0 violations and 0 warnings, or at least one error for a file
    shown with errors on purpose."""
    try:
        listed = subprocess.run(["node", str(HERE / "inline-files.mjs")], capture_output=True, text=True,
                                encoding="utf-8", check=True).stdout
    except (OSError, subprocess.CalledProcessError) as error:
        return ["inline-files.mjs: %s" % getattr(error, "stderr", None) or error]
    errors = []
    with tempfile.TemporaryDirectory() as tmp:
        for file in json.loads(listed):
            where = "the page file " + file["name"]
            # a file of 0.4 uses no package it does not name: one that says the standard package draws it
            # has to name the standard series in its header record
            if not re.search(r'@RNL\(type="header"\)\s*\{[^}]*@USE-PACKAGE\(name="rnl-std-all", version="0\.4"\)',
                             file["text"]):
                errors.append("%s: no header record with @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\")" % where)
            path = Path(tmp) / file["name"]
            path.write_text(file["text"], encoding="utf-8", newline="\n")
            chk = subprocess.run([str(rnl), "check", str(path)], capture_output=True, text=True, encoding="utf-8")
            m = COUNTS.search(chk.stdout)
            if not m:
                errors.append("%s: rnl check printed no summary:\n%s%s" % (where, chk.stdout, chk.stderr))
                continue
            n_err, n_vio, n_warn = int(m.group(1)), int(m.group(2)), int(m.group(3))
            found = "\n".join(l for l in chk.stdout.splitlines() if l.startswith(("error", "violation", "warning")))
            if file["expect"] == "errors":
                if not n_err:
                    errors.append("%s: shown with errors on purpose, but rnl check finds none" % where)
            elif n_err or n_vio or n_warn:
                errors.append("%s: rnl check finds %d errors, %d violations and %d warnings:\n%s"
                              % (where, n_err, n_vio, n_warn, found))
    return errors


def page_scripts(files):
    """{page: the paths of the scripts it loads}, and {script: its page} for each script only one page loads."""
    loads = {page: ["assets/" + name for name in SCRIPT_TAG.findall(files[page]) if "assets/" + name in files]
             for page in PAGES}
    users = {}
    for page, scripts in loads.items():
        for script in scripts:
            users.setdefault(script, []).append(page)
    return loads, {script: pages[0] for script, pages in users.items() if len(pages) == 1}


def coverage(files, code):
    """{page: (translated, all)} of the text groups a page shows in one language, its scripts' with its own."""
    loads, _ = page_scripts(files)
    found = {}
    for page, scripts in loads.items():
        counts = [I18N.coverage(files[path], code, path) for path in [page, *scripts]]
        found[page] = (sum(c[0] for c in counts), sum(c[1] for c in counts))
    return found


def plain_analog_badge(code, lazy=True):
    """40px ecosystem inclusion card: Simplified Chinese on zh, English on all other locales."""
    if code == "zh":
        href, light, dark, width, alt = (
            PLAIN_ANALOG_BASE + "zh/",
            PLAIN_ANALOG_BASE + "badges/v1/card-included-zh-light.svg",
            PLAIN_ANALOG_BASE + "badges/v1/card-included-zh-dark.svg",
            227,
            "PlainAnalog 已收录",
        )
    else:
        href, light, dark, width, alt = (
            PLAIN_ANALOG_BASE,
            PLAIN_ANALOG_BASE + "badges/v1/card-included-light.svg",
            PLAIN_ANALOG_BASE + "badges/v1/card-included-dark.svg",
            236,
            "Included in PlainAnalog Design Flow",
        )
    loading = ' loading="lazy"' if lazy else ""
    return (
        f'<a class="eco-badge" href="{href}" rel="noopener">'
        f'<img class="eco-badge-light" src="{light}" width="{width}" height="40"{loading} decoding="async" alt="{alt}">'
        f'<img class="eco-badge-dark" src="{dark}" width="{width}" height="40"{loading} decoding="async" alt="{alt}">'
        f'</a>'
    )


def plain_analog_pill(code):
    """24px ecosystem inclusion pill for the top navigation bar."""
    if code == "zh":
        href, light, dark, width, alt = (
            PLAIN_ANALOG_BASE + "zh/",
            PLAIN_ANALOG_BASE + "badges/v1/included-zh-light.svg",
            PLAIN_ANALOG_BASE + "badges/v1/included-zh-dark.svg",
            146,
            "PlainAnalog 收录",
        )
    else:
        href, light, dark, width, alt = (
            PLAIN_ANALOG_BASE,
            PLAIN_ANALOG_BASE + "badges/v1/included-light.svg",
            PLAIN_ANALOG_BASE + "badges/v1/included-dark.svg",
            170,
            "PlainAnalog Included",
        )
    return (
        f'<a class="eco-badge eco-badge-pill" href="{href}" rel="noopener">'
        f'<img class="eco-badge-light" src="{light}" width="{width}" height="24" decoding="async" alt="{alt}">'
        f'<img class="eco-badge-dark" src="{dark}" width="{width}" height="24" decoding="async" alt="{alt}">'
        f'</a>'
    )


def plain_analog_dt(code):
    """Label for the PlainAnalog row in the homepage project titleblock."""
    return "生态" if code == "zh" else "Ecosystem"


def build_language(files, index, version, linux=False, macos=False, packages=False, local=False, local_packages=False,
                   vscode=False, serve=False):
    """Return {relative path: text} for one language, including the standalone pages. Both kinds
    of release block are checked for Chinese before the ones that do not apply are dropped. A page
    less translated than site_i18n.SHOWN_IN_ENGLISH_BELOW is shown in English, with the scripts only
    it loads, and every page not wholly translated says so (decision 0015)."""
    code, prefix = LANGS[index]
    files = {path: I18N.only(text, code) for path, text in files.items()}
    counts = coverage(files, code)
    english = {page for page, (done, total) in counts.items() if done < SHOWN_IN_ENGLISH_BELOW * total}
    _, own = page_scripts(files)
    out = {path: I18N.localize(text, code, path, english=(path if path in PAGES else own.get(path)) in english)
           for path, text in files.items()}
    out = {path: text.replace("{{locale-css}}", I18N.css(code)) for path, text in out.items()}
    for page in PAGES:
        tokens = {"html-lang": I18N.locales[code]["html_lang"], "locale-code": code, "font-href": escape(I18N.font_url(code), quote=True),
                  "language-menu": I18N.menu(code, lambda target: "../" + target + "/" + ("" if page == "index.html" else page)),
                  "spec-root": "spec/" if I18N.standard(code) == code else "../" + I18N.standard(code) + "/spec/",
                  "translation-notice": I18N.notice(code, *counts[page]),
                  "ai-translation-notice": I18N.ai_notice(code, page),
                  "viewer-tour": viewer_tour(code),
                  "glossary": glossary_html(code) if page == "glossary.html" else "",
                  "plain-analog-badge": plain_analog_badge(code, lazy=True),
                  "plain-analog-hero-badge": plain_analog_badge(code, lazy=False),
                  "plain-analog-pill": plain_analog_pill(code),
                  "plain-analog-dt": plain_analog_dt(code)}
        tokens.update({"nav-" + key: escape(I18N.message(code, key))
                       for key in ("intro", "tour", "spec", "packages", "gallery", "tools", "agents", "pages", "translation")})
        for key, value in tokens.items():
            out[page] = out[page].replace("{{" + key + "}}", value)
        if I18N.standard(code) != code:
            out[page] = re.sub(r'(\shref=")spec/', r'\1../' + I18N.standard(code) + '/spec/', out[page])
    errors = []
    for path, text in out.items():
        errors += check_leaks(text, "%s (%s)" % (path, code), code)
    if errors:
        raise BuildError("\n".join(errors))
    out = {path: release(text, version, linux, macos, packages, local, local_packages, vscode, serve) for path, text in out.items()}
    for page, single in PAGES.items():
        out[page] = out[page].replace("<!doctype html>\n", "<!doctype html>\n" + NOTICE, 1)
        if single:
            out[single] = standalone(page, out, SITE_URL + prefix)
        out[page] = with_beacon(out[page], page)
    return out


def with_beacon(html, page):
    """The page with the analytics' beacon (BEACON) just before its </body>."""
    at = html.rfind("</body>")
    if at < 0 or html.count("</body>") != 1:
        raise BuildError("src/%s needs exactly one </body>, before which the analytics' beacon goes" % page)
    return html[:at] + BEACON + "\n" + html[at:]


def standalone(page, out, page_url):
    """Inline the page's styles and scripts, and point relative links at the published site."""
    html = out[page]

    def inline(tag, m):
        name = "assets/" + m.group(1)
        if name not in out:
            raise BuildError("%s references %s, which does not exist" % (page, name))
        body = out[name]
        if tag == "script" and "</script" in body.lower():
            raise BuildError(name + " contains </script and cannot be inlined")
        return "<%s>\n%s\n</%s>" % (tag, body, tag)
    html = STYLE_TAG.sub(lambda m: inline("style", m), html)
    html = SCRIPT_TAG.sub(lambda m: inline("script", m), html)

    def inline_image(m):
        path = SRC / m.group(2)
        mime = "image/svg+xml" if path.suffix == ".svg" else "image/png"
        return m.group(1) + "data:" + mime + ";base64," + b64encode(path.read_bytes()).decode("ascii") + '"'
    html = re.sub(r'(\s(?:src|href)=")(assets/[^"<>]+\.(?:svg|png))"', inline_image, html)
    if 'src="assets/' in html or 'href="assets/' in html:
        raise BuildError("the standalone version of %s still references assets/" % page)

    def absolute(m):
        url = m.group(2)
        if re.match(r"(#|[a-z][a-z0-9+.-]*:|//)", url):
            return m.group(0)
        base = page_url
        if url.startswith("./"):
            url = url[2:]
        while url.startswith("../"):
            url = url[3:]
            base = base[:base.rstrip("/").rfind("/") + 1]
        return m.group(1) + base + url + '"'
    return re.sub(r'(\s(?:href|data-viewer-url)=")([^"]*)"', absolute, html)


def redirect(target, lang, text):
    """A page that leads to `target`, an address relative to the root of the site, where the page is,
    with the query and the section of its own address. GitHub Pages has no redirects of its own: the
    script leads there at once, and the refresh where scripts do not run."""
    return ('<!doctype html>\n<html lang="%s">\n<head>\n<meta charset="utf-8">\n<title>Rich Netlist (RNL)</title>\n'
            '<link rel="canonical" href="%s%s">\n<meta http-equiv="refresh" content="0; url=%s">\n'
            '<script>var to = "%s"; if (location.protocol === "file:" && /\\/$/.test(to)) to += "index.html";\n'
            'location.replace(to + location.search + location.hash);</script>\n</head>\n'
            '<body><p><a href="%s">%s</a></p></body>\n</html>\n') % (lang, SITE_URL, target, target, target, target, text)


def home():
    """Choose a saved locale, then the browser's supported preferences, then English: among the published
    languages, as an incubating one is not offered."""
    codes = I18N.published
    choices = sorted([(match, code) for code in codes for match in I18N.locales[code]["matches"]],
                     key=lambda item: len(item[0]), reverse=True)
    alternates = "\n".join(f'<link rel="alternate" hreflang="{I18N.locales[code]["html_lang"]}" href="{SITE_URL}{DIRS[code]}">'
                           for code in codes)
    links = " · ".join(f'<a href="{DIRS[code]}" hreflang="{I18N.locales[code]["html_lang"]}" lang="{I18N.locales[code]["html_lang"]}">{escape(I18N.locales[code]["name"])}</a>'
                       for code in codes)
    return f'''<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1"><title>Rich Netlist (RNL)</title>
{alternates}
<link rel="alternate" hreflang="x-default" href="{SITE_URL}{HOME}">
<script>
var codes = {json.dumps(codes)}, choices = {json.dumps(choices)}, selected;
try {{ selected = localStorage.getItem('rnl-site-language'); }} catch (error) {{}}
if (codes.indexOf(selected) === -1) {{
  var preferences = navigator.languages || [navigator.language || ''];
  selected = {json.dumps(I18N.default)};
  outer: for (var i = 0; i < preferences.length; i++) {{
    var language = preferences[i].toLowerCase();
    for (var j = 0; j < choices.length; j++) {{
      var match = choices[j][0];
      if (language === match || language.indexOf(match + '-') === 0) {{ selected = choices[j][1]; break outer; }}
    }}
  }}
}}
var to = selected + '/';
if (location.protocol === 'file:') to += 'index.html';
location.replace(to + location.search + location.hash);
</script>
<noscript><meta http-equiv="refresh" content="0; url={HOME}"></noscript></head>
<body><p>{links}</p></body></html>
'''


def redirects():
    """The pages at the root of the site: index.html, which leads to the pages in the browser's language,
    and the old addresses of the Chinese pages, which lead to the same pages under zh/ whatever the
    browser's language."""
    out = {"index.html": home()}
    for page, single in PAGES.items():
        if page in NEW_PAGES:
            continue
        for name in (page, single):
            if name and name != "index.html":
                out[name] = redirect(MOVED + name, "en", "This page has moved to " + MOVED + name)
    return out


def build(version=None, incubating=False, online=False):
    """Build every page in every published language, and with `incubating` in the others too, with the
    files of the desktop viewer's release `version`, or None for no release yet, and the pages at the
    root that lead to them. `online` lets the report of translation.html read what other repositories
    publish."""
    files = sources()
    errors = [f"src/{path}: a translation written beside the English: translations go into i18n/<lang>/site/{path}.json; "
              f"python scripts/i18n/migrate_site.py moves them there" for path, text in files.items()
              if any(len(I18N.parts(m.group())[0]) > 1 for m in GROUP.finditer(text))]
    errors += [f"i18n/languages.json: the shared messages of {code} written in the registry: translations go into "
               f"i18n/{code}/site/messages.json" for code, entry in I18N.entries.items()
               if code != I18N.default and entry.get("messages")]
    if errors:
        raise BuildError("\n".join(errors))
    if files["index.html"].count(TIMELINE) != 1:
        raise BuildError("src/index.html needs exactly one {{timeline}} marker")
    files["index.html"] = files["index.html"].replace(TIMELINE, timeline_html())
    if files["timeline.html"].count(TIMELINE_FULL) != 1:
        raise BuildError("src/timeline.html needs exactly one {{timeline-full}} marker")
    files["timeline.html"] = files["timeline.html"].replace(TIMELINE_FULL, timeline_html(full=True))
    if files["translation.html"].count(TRANSLATION_STATUS) != 1:
        raise BuildError("src/translation.html needs exactly one {{translation-status}} marker")
    if files["glossary.html"].count(GLOSSARY) != 1:
        raise BuildError("src/glossary.html needs exactly one {{glossary}} marker")
    files["translation.html"] = files["translation.html"].replace(TRANSLATION_STATUS, translation_status_html(online))
    ex = examples()
    errors = []
    for path, text in files.items():
        errors += check_groups(text, "src/" + path) + check_release(text, "src/" + path)
        errors += [e for code in CODES for e in I18N.catalog_errors(code, path)]
    for page in PAGES:
        if files[page].count("{{translation-notice}}") != 1:
            errors.append("src/%s needs exactly one {{translation-notice}} marker, after its hero" % page)
        if files[page].count("</header>{{ai-translation-notice}}") != 1:
            errors.append("src/%s needs exactly one {{ai-translation-notice}} marker, right after its top bar" % page)
        if files[page].count(PLAIN_ANALOG_BADGE) != 1:
            errors.append("src/%s needs exactly one %s marker, in its footer" % (page, PLAIN_ANALOG_BADGE))
        if files[page].count(PLAIN_ANALOG_PILL) != 1:
            errors.append("src/%s needs exactly one %s marker, in its topbar" % (page, PLAIN_ANALOG_PILL))
    if files["index.html"].count(PLAIN_ANALOG_HERO_BADGE) != 1 or files["index.html"].count(PLAIN_ANALOG_DT) != 1:
        errors.append("src/index.html needs exactly one %s and %s marker in its titleblock" % (PLAIN_ANALOG_DT, PLAIN_ANALOG_HERO_BADGE))
    errors += check_examples(files, ex)
    errors += check_logo()
    if errors:
        raise BuildError("\n".join(errors))
    result = {}
    linux = has_linux_release(version)
    macos = has_macos_release(version)
    packages = has_packages_release(version)
    local = has_local_release(version)
    local_packages = has_local_packages_release(version)
    vscode = has_vscode_release(version)
    serve = has_serve_release(version)
    for index, (code, prefix) in enumerate(LANGS):
        if code not in I18N.published and not incubating:
            continue
        for path, text in build_language(files, index, version, linux, macos, packages, local, local_packages, vscode, serve).items():
            result[prefix + path] = text
        # Brand images are copied verbatim; only prose and scripts need localization.
        for path in sorted((SRC / "assets").rglob("*")):
            if path.suffix in (".svg", ".png"):
                result[prefix + path.relative_to(SRC).as_posix()] = path.read_bytes()
    for name, text in ex.items():
        result["examples/" + name] = text
    result.update(redirects())
    return result


def write(result, out):
    # Start the default output directory from empty; keep the directory itself, since a local
    # preview server may be serving it.
    if out == DEFAULT_OUT and out.exists():
        for child in out.iterdir():
            if child.is_dir():
                shutil.rmtree(child)
            else:
                child.unlink()
    for path, text in result.items():
        target = out / path
        target.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(text, bytes):
            target.write_bytes(text)
        else:
            target.write_text(text, encoding="utf-8", newline="\n")


GUIDE = """RNL introduction pages

rnl-intro/ is the complete site: open rnl-intro/en/index.html, or the index.html in the folder of
another language, such as rnl-intro/zh/index.html, or upload the folder to any static host, where
its root leads to the pages in the browser's language.
.nojekyll makes GitHub Pages publish it as is.
language.html next to each index.html is the language tour, tools.html the page of the viewers, and
packages.html the gallery of the standard packages; the web viewer itself, the pages of the standard
and the gallery's data are published with the site, not packed here.
The *-standalone.html files in each language folder are single files with everything inlined.
Fonts load from Google Fonts; offline, system fonts are used and the pages still work.
"""


def pack(result, zip_path):
    """The site in a zip, without the old addresses of the Chinese pages, which only the published site has."""
    old = set(redirects()) - {"index.html"}
    with zipfile.ZipFile(zip_path, "w", compression=zipfile.ZIP_DEFLATED) as zf:
        for path, text in sorted(result.items()):
            if path in old:
                continue
            zf.writestr("rnl-intro/" + path, text)
        zf.writestr("rnl-intro/.nojekyll", "")
        zf.writestr("README.txt", GUIDE)


def main():
    ap = argparse.ArgumentParser(description="Build the pages of the RNL site in every language.")
    ap.add_argument("--check", action="store_true", help="check the sources and write nothing")
    ap.add_argument("--out", type=Path, default=DEFAULT_OUT, help="output directory (default: site/dist)")
    ap.add_argument("--zip", type=Path, help="also pack the built site into this zip file")
    ap.add_argument("--viewer-version", metavar="VERSION",
                    help="link the files of this release of the desktop viewer, such as 0.1.0, instead of the "
                         "newest tag viewer-vX.Y.Z; none for no release yet")
    ap.add_argument("--rnl", metavar="PATH",
                    help="also check and render site/examples/*.sp with this rnl command")
    ap.add_argument("--incubating", action="store_true",
                    help="also build the pages of the languages not yet published, for a preview or a test")
    ap.add_argument("--online", action="store_true",
                    help="let the translation status read what rnl-gallery and rnl-packages publish")
    args = ap.parse_args()
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(errors="backslashreplace")
    if args.viewer_version is None:
        version = newest_viewer_release()
    elif args.viewer_version == "none":
        version = None
    elif VERSION.fullmatch(args.viewer_version):
        version = args.viewer_version
    else:
        ap.error("--viewer-version takes a version such as 0.1.0, or none")
    try:
        # a check reads every language, published or not
        result = build(version, incubating=args.incubating or args.check, online=args.online)
        if args.rnl is not None:
            rnl = find_rnl(args.rnl)
            rnl_errors = check_examples_rnl(rnl) + check_inline_rnl(rnl)
            if rnl_errors:
                raise BuildError("\n".join(rnl_errors))
    except BuildError as e:
        print(e, file=sys.stderr)
        print("build failed", file=sys.stderr)
        return 1
    groups = len(GROUP.findall("\n".join(sources().values())))
    if args.check:
        msg = "ok: %d text groups, each in %s, and %d example files" % (groups, " and ".join(CODES), len(examples()))
        if args.rnl is not None:
            msg += " (checked and rendered with rnl), and the files the pages show (checked with rnl)"
        print(msg)
        return 0
    out = args.out.resolve()
    write(result, out)
    print("built %d files into %s (%d text groups)" % (len(result), out, groups))
    for code, prefix in LANGS:
        if code not in I18N.published and not args.incubating:
            print("  %s: not built, as it is not published (--incubating builds it)" % code)
            continue
        for page in PAGES:
            print("  %s: %s" % (code, out / prefix / page))
    print("  the root uses a saved language or supported browser preferences, falling back to %s; "
          "legacy root addresses lead to %s" % (HOME, MOVED))
    if version:
        print("the page of the tools links to the desktop viewer %s (tag viewer-v%s)" % (version, version))
    else:
        print("the page of the tools says the desktop viewer's first release is coming (no tag viewer-vX.Y.Z)")
    if args.zip:
        pack(result, args.zip)
        print("packed %s" % args.zip.resolve())
    return 0


if __name__ == "__main__":
    sys.exit(main())
