# Decision records

Each settled project decision gets one numbered file: its context, the decision, and its consequences. A record is never rewritten to reverse a decision; a later record supersedes it and both link to each other.

Status values are `proposed`, `accepted`, and `superseded by NNNN`.

Decisions made before this log started, including those from the first architecture review, are recorded in the revision notes of the [toolchain architecture](../rnl-toolchain-architecture.md).

| No. | Decision | Status |
| --- | --- | --- |
| [0001](0001-canonical-rnl-documents.md) | This repository is the canonical home of the RNL documents | superseded by [0006](0006-language-versions-from-research-repository.md) |
| [0002](0002-licenses.md) | MIT for code, CC-BY-4.0 for specification and documentation, CC0-1.0 for data | accepted |
| [0003](0003-npm-scope.md) | npm packages use the `@rich-netlist` scope | accepted |
| [0004](0004-contribution-terms.md) | Contributions are licensed under the path's license, without sign-off or CLA | accepted |
| [0005](0005-github-organization.md) | The repository lives in the `rich-netlist` GitHub organization | accepted |
| [0006](0006-language-versions-from-research-repository.md) | Language versions are worked out in a research repository and published here | accepted |
| [0007](0007-publishing-the-standard.md) | The standard is published in several forms built from one Markdown source | accepted |
| [0008](0008-shared-core-per-platform-frontends.md) | One shared Rust core decides the drawing; frontends are per platform | accepted |
| [0009](0009-fonts-shipped-with-the-core.md) | The core ships Noto Sans SC and lays out text with its metrics | accepted |
| [0010](0010-desktop-viewer-solves-as-a-preview.md) | The desktop viewer solves as a preview and saves a solved copy; it never changes the files it opens | accepted; its second point is changed by [0011](0011-viewers-edit-the-text-and-write-only-what-the-user-saves.md) |
| [0011](0011-viewers-edit-the-text-and-write-only-what-the-user-saves.md) | The viewers edit the text, and write a file only when the user has edited it and saves it | accepted |
| [0012](0012-public-packages-use-an-immutable-catalog.md) | Optional public packages use a separate repository and an immutable catalog | accepted; implemented in #156 (core 0.2.0); its bilingual summaries are changed by [0015](0015-english-is-the-only-core-language.md) |
| [0013](0013-independent-release-lines.md) | Core, Viewer and language standard have independent releases; latest belongs to core | accepted; implemented in #168, first core release 0.2.0 with npm `latest` |
| [0014](0014-inspection-overlay-geometry.md) | Shared inspection overlay geometry, with frontend styling and optional SVG export | accepted; implemented in #176 (core 0.3.0) |
| [0015](0015-english-is-the-only-core-language.md) | English is the only core language; every other language, Chinese included, is a translation | accepted; implemented in steps; points 3 and 7 amended by [0016](0016-english-terms-are-normative-each-language-keeps-a-glossary.md) |
| [0016](0016-english-terms-are-normative-each-language-keeps-a-glossary.md) | The English terms are the only normative ones; each language keeps its own glossary | accepted; implemented in #288 |
| [0017](0017-isolate-language-0-4-packages.md) | Language 0.4 packages stay separate from earlier languages; published 0.2/0.3 behavior stays | accepted |
| [0018](0018-usage-points-and-body-coordinates.md) | Usages in 0.4 have their own points; general body coordinates translate from them | accepted |
| [0019](0019-pin-identity-in-language-0-4.md) | Pins in 0.4 keep their identity through symbol bindings, geometry and writeback | accepted; implemented (core 0.5.6) except the pin editing interface, which waits for an editor |
| [0020](0020-named-subobject-handles.md) | Named sub-object handles stay distinct from their resolved pin identities | accepted; implemented in #412 (core 0.5.6) |
| [0021](0021-format3-unified-library.md) | Format 3 unified manifests, scoped libraries and controlled desktop networking | accepted (targeted for 0.7.0) |
