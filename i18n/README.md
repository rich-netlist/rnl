# i18n

The start for anyone who translates RNL, or maintains one of its languages: what there is to translate, how far each language is, and how a language is added or brought up to date.

English is the project's only core language ([decision 0015](../docs/decisions/0015-english-is-the-only-core-language.md)). New content may be published in English alone. Every other language is a translation that follows the English; wherever a translation has no text, the English is shown. A missing or stale translation is reported, and never fails a check or a build.

| File | Content |
| --- | --- |
| [`languages.json`](languages.json) | The one list of languages: code, native name, HTML language, how browsers' languages match it, fonts, the English of the site's shared messages, and `status`, `published` or `incubating` |
| [`viewer-languages.json`](viewer-languages.json) | The languages of the viewers' interface, written from `languages.json` and the catalogs by `node scripts/i18n/viewer-locales.mjs`: those `published` with a catalog of the viewers, English first. Run it after a language is published or gains `viewer.json`; a test says when it is not current. |
| [`surfaces.json`](surfaces.json) | Every kind of text there is to translate, a *surface*: where its English is, where each language's translation goes, and the texts that are not translated, with the reason |
| [`../scripts/i18n/status.py`](../scripts/i18n/status.py) | The report: how far each language is in each surface, what is missing, what is stale |
| `<lang>/` | The catalogs of one language (from the later steps below) |

## How far each language is

The site shows it on [translation.html](https://rich-netlist.github.io/rnl/en/translation.html), built with each deployment. Locally:

```bash
python scripts/i18n/status.py
```

prints one row per surface and one column per language, such as `1371/1371` or `1/1, 1 stale`. For one language in detail, with what is missing, what is stale and since when:

```bash
python scripts/i18n/status.py --lang zh
```

For the files of a language, those that exist and those still to be written, also of one not registered yet:

```bash
python scripts/i18n/status.py files ja
```

`report --markdown` and `--json` give the same in Markdown and in JSON. `--online` also reads what rich-netlist/rnl-gallery and rich-netlist/rnl-packages publish. `--base origin/main` also compares with that commit, as a pull request does. The workflow [`i18n.yml`](../.github/workflows/i18n.yml) runs `check` on every pull request and puts the report into the summary of the run.

## Where a language's translations go

Five places, the same for every language:

| What | Where | Example |
| --- | --- | --- |
| Catalogs of short texts and of the site's pages, keyed by the English | `i18n/<lang>/` | `i18n/ja/viewer.json`, `i18n/ja/site/index.html.json` |
| The VS Code extension's manifest and host messages | `apps/vscode/` | `apps/vscode/package.nls.ja.json`, `apps/vscode/l10n/bundle.l10n.ja.json` |
| Whole documents | beside their source, `<name>.<lang>.<ext>` | `spec/rnl-0.3-guide.ja.md`, `spec/rich-netlist.ja.md` |
| The standard's chapters | `spec/<version>/<lang>/` | `spec/0.3/ja/ch01.md` |
| An alias package, so that files can be written with the language's own words | `libraries/standard/<series>/alias-<lang>.rnl` | `libraries/standard/0.4/alias-zh.rnl` |

The catalogs of the site are named after the file of their English, `i18n/<lang>/site/<path under site/src/>.json`, such as `timeline.json.json` for the timeline and the releases' summaries; the shared messages of `languages.json` are in `i18n/<lang>/site/messages.json`, keyed by their names, such as `intro`, rather than by their English. The VS Code extension's catalogs sit in `apps/vscode/`, named with the locale code VS Code expects (`codes.vscode` in `languages.json`, such as `zh-cn` and `zh-tw`, else `<lang>`); an entry not translated yet is omitted rather than set to `null`, so VS Code shows the English.

An alias package is part of the language (16.5 of the standard), not a translation of an interface; whether a language has one is decided with the standard.

**A glossary**, `i18n/<lang>/glossary.json`, gives how the language renders RNL's English terms ([decision 0016](../docs/decisions/0016-english-terms-are-normative-each-language-keeps-a-glossary.md)). The English terms are the only normative ones; a glossary is a convention for translating and talking about RNL, not part of the standard, and two languages' glossaries are independent. The site shows it as `glossary.html` in that language, and every translated page links to it.

```json
{"language": "zh", "terms": [
  {"en": "usage", "term": "用例", "kind": "rnl", "note": "rnl-zh: 用例 is usage."},
  {"en": "selection", "term": "筛选", "avoid": ["选择"], "kind": "rnl"}
]}
```

- `en`, the English term, and `term`, its rendering, are required; `sense` tells apart the senses of one English term; `avoid` lists variants not to use; `kind` is `rnl`, `circuit`, `command` or `general`; `note` is optional. A draft says `"draft": true`.
- Follow the glossary when translating; where a term seems wrong, change the glossary in the same pull request.
- The first occurrence of an RNL term in a page or document carries its English in brackets, as in 用例（usage）.

Chinese is moving to the same places in steps (below); `surfaces.json` names where it is now, and `status.py files zh` lists it.

## Formats

**A catalog** is a JSON object keyed by the English text:

```json
{
  "&Open File...\tCtrl+O": "ファイルを開く(&O)...\tCtrl+O",
  "Open {0}": "{0} を開く",
  "Same task, two ways.": null
}
```

- A text is the translation; `null` is one not made yet, shown in English; `""` is a text left out on purpose, where the language needs none.
- Placeholders such as `{0}` or `{name}` are kept. One may be left out where the language does not need it, such as the `{1}` that gives English its plural's "s", but none may be added.
- The shortcut after a tab, such as `\tCtrl+O`, is kept as it is. A menu label has at most one access key, `&`.
- In the site's catalogs, markup such as `<b>`, `<code>` and `<a href="…">` is kept with its addresses. The translation has no more straight quotes, `'` and `"`, and no more backslashes than the English: use typographic quotes, ’ “ ”, since the site puts the text into scripts' strings.
- A key is the English with its runs of white space as one space. When the English changes, the old entry no longer matches: the report pairs it with the new English it most resembles and shows both, with the old translation.

**A whole document** starts with the source it was translated from and the start of that source's SHA-256, its line ends as LF:

```text
<!-- translated from spec/rnl-0.3-guide.md sha256:7d09a86edc40 -->
```

The line is not shown on GitHub or on the site. Once a translation is in line with its source again:

```bash
python scripts/i18n/status.py stamp spec/rnl-0.3-guide.ja.md
```

`--as-of COMMIT` stamps it with the source as it is in that commit instead, such as the one that last changed the translation. The chapters of the standard keep their own stamp, `<!-- translated from en/ch01.md sha256:… -->`, written by `python scripts/spec/build.py --stamp`.

## Checks

`python scripts/i18n/status.py check` fails only on a format error, in any language:

- a catalog that is not a JSON object of texts or `null`;
- a placeholder the English does not have, a changed shortcut, a second access key;
- markup that `scripts/site_i18n.py` does not read;
- a document whose first line looks like a stamp but is not one, or names another source;
- `languages.json`, `surfaces.json` or a glossary themselves malformed.

It reports, without failing:

- what is missing;
- what is stale, with the commit it was translated from and since when;
- entries of a catalog that the English no longer has;
- documents whose headings, lists, tables or code differ from their source;
- on a pull request, an English text that changed while the translation beside it did not.
- a catalog text that uses a variant its language's glossary lists under `avoid`, where its English has the term.

## Adding a language, or bringing one up to date

1. Run `python scripts/i18n/status.py files <lang>`, and choose what to start with. The site's navigation and introduction, the page for agents and the viewers are what a reader meets first.
2. Write the translations in the places it lists, in the formats above. Translating with a machine or an AI model for a first draft is fine; a native speaker reviews the language before it is shown.
3. Open a pull request titled `i18n(<lang>): …`. The summary of its checks shows how far the language is.
4. A language is shown in the language menus of the site and the viewers, `published`, when the site's navigation, introduction and page for agents are fully translated, its other pages at least 80% and the viewers at least 95%, and a native speaker named in `languages.json` has reviewed it. A language translated by AI may be shown before that review with `"ai_translated": true` in its entry: every page of it then says, in English, that it was translated by AI and may contain errors, with a link to report one ([decision 0015](../docs/decisions/0015-english-is-the-only-core-language.md), point 8). The review removes the field.

Anyone may update a translation at any time, in a pull request of its own. A pull request that changes English text need not change any translation.

**What works now, and what comes in the later steps of decision 0015:**

| Step | What it gives | State |
| --- | --- | --- |
| 1 | This folder, the report, stamps on `README.zh.md` (since removed: the READMEs are in English only) and `site/src/llms.zh.txt` (since removed: `llms.txt` is in English only) | done |
| 2a | The viewers: every text of the interface written where the scan finds it, `tr()` marking those that reach `m()` through a variable; counts as whole phrases; the entries the interface no longer has removed | done |
| 2b | The viewers: the catalog in `i18n/<lang>/viewer.json`, the language menu from `languages.json`, a manifest's title in any language, public packages' summaries in English alone; a pseudo language in the page's tests | done |
| 3a | The site reads the catalogs in `i18n/<lang>/site/` and checks their format; a page under 80% translated is shown in English, and every page not wholly translated says so ([site/README.md](../site/README.md#adding-a-language)) | done |
| 3b | The site: the Chinese of `site/src/`, the summaries of the packages among it, moved into `i18n/zh/site/`; the build refuses a translation written beside the English | done |
| 3c | The site: the Chinese of the timeline and of the shared messages moved into `i18n/zh/site/timeline.json.json` and `messages.json`, the releases' summaries in English alone; the build refuses a translation written in `languages.json` or `site/src/timeline.json` | done |
| 3d | The site: an `incubating` language built only on demand and offered nowhere; the page of this report, [translation.html](https://rich-netlist.github.io/rnl/en/translation.html), linked from every footer; the site's tests independent of how complete a translation is | done |
| 4 | The standard: a stale Chinese chapter reported rather than stopping the build, with a notice on its page; the fixed phrases of Annex A in `i18n/<lang>/spec.json`; translations of the standard in further languages; stamps on the short guide and the principles | to come |
| 5 | rnl-packages: the summaries of new records in English alone, their translations in `summaries/<lang>.json` outside the immutable records, read by the site's gallery and the report; rnl-gallery: a warning for a translation left as it was when its entry's English changed | done |

A new language is registered as `incubating`: the site builds its pages only with `python site/build.py --incubating`, and neither the site's nor the viewers' menus offer it until its `status` is `published`.

## Not translated

`surfaces.json` lists these with their reasons:

- the diagnostics of the core and the command line, whose wording and language the standard leaves open (7.6), and the command line's usage text;
- the skill package for agents;
- the repositories' documentation: the READMEs of rnl, rnl-packages and rnl-gallery, with no translation beside them, and the documents for developers (`docs/`, the READMEs of the crates, apps and packages, `CONTRIBUTING.md`);
- the bodies of release notes: only their one-sentence summary for the timeline is translated;
- comments in code and in package files, and the tags of the gallery.

Fonts are not a translation, but a language may need them. The core and the viewers draw with Noto Sans SC ([decision 0009](../docs/decisions/0009-fonts-shipped-with-the-core.md)). Han characters are drawn in their Chinese forms; Hangul and other scripts are drawn in a font of the system's. A Japanese or Korean interface would need the matching faces.
