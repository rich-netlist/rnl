# Documentation map

- [RNL Manifest Format 3](manifest-format-3.md) specifies library and project files, lookup rules, patches, host integration and migration from Format 2.
- [Release procedures](releases.md) cover the independent core, Viewer and language lines, build rehearsals, downloads and publication recovery.

- [Toolchain architecture](rnl-toolchain-architecture.md) is the proposal for the runtime, solver, viewer/editor, repository layout, and distribution. It records requirements and recommendations, not an implemented system.
- [Supported profile of standard 0.3 revision 2](supported-profile-0.3.md) records the toolkit’s section-by-section support, limitations and test evidence; the [vocabulary audit](profile-vocabulary-audit.md) covers every standard keyword and parameter.
- [Roadmap](roadmap.md) is the single list of completed bootstrap work and future milestones.
- [Decision records](decisions/README.md) log settled project decisions, one file per decision.
- [`../spec/`](../spec/README.md) holds the RNL language standard and its principles.

The architecture proposal and the principles were migrated from Analog Canvas on 2026-09-24, with the syntax draft 0.1-draft.2 that standard 0.2 has since replaced; each file names its source commit at the top ([decision 0001](decisions/0001-canonical-rnl-documents.md)). Language versions are now worked out in the maintainer's research repository and published in `spec/` ([decision 0006](decisions/0006-language-versions-from-research-repository.md)), in several forms built from one source ([decision 0007](decisions/0007-publishing-the-standard.md)).
