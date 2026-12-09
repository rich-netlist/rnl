# RNL language standard, version 0.4

RNL (Rich Netlist) is written in the comments of a circuit netlist. It describes how the circuit is drawn as a schematic and what its parts mean, while the netlist alone defines the circuit. This document is the standard of version 0.4 of the language.

- The English text is normative. Its translations, named `rnl-0.4.<lang>.md` after a language tag such as `zh` or `ja`, are informative; where a translation differs, the English text prevails.
- The word list `rnl-words-0.4.json` and its schema `rnl-words-0.4.schema.json` are part of this standard (5.3, Annex A).
- The principles of RNL are in `rich-netlist.md` (English, authoritative; translations: `rich-netlist.<lang>.md`); this standard refers to them as "Principles".
- Versions 0.x make no promise of compatibility with each other (16.1).
- This text revises version 0.3 by the draft of version 0.4 of 2026-11-19; Annex D lists the changes.

**Changes in this revision of 0.4**, each of which can change the reading of a file written before:

1. An included file's top-level records are records of the level that includes it (6.1). Its rules act there, its `$` and `%` names are that level's, and the include line's place orders them (2.6).
2. A name that a later file binds again overrides, with a hint (6.6).
3. Of the records of the solver of several files in an include chain, the topmost file's take effect (17).
4. Comment records, `type="comment"` (2.10).
5. `circuit` on records of the solver: a record whose circuit has changed takes no effect (17).
6. In a record of the solver, a name not found is a warning, not an error (7.6, 17).
7. The `numbering` check of 5.9 is computed with FNV-1a instead of SHA-256. A file written before has its numbered statements off until its levels are solved again.
8. `hash` is a tool's hint only; the standard no longer describes what it covers (17).
9. The standard no longer names file suffixes; the language a file starts in, and whether it is a package file, are inputs to the tool (2.2, 2.7).
10. A long string value is written in pieces: inside brackets, strings written as a value and separated only by white space and comments are one string (3.7). A record head may hold one too: the one change to the outer form (16.1).
11. The header record of an included file fills in for the level that includes it: a package of a name that level has none of counts as written in its header record, its rules acting there too; of several included files that write one name, the first in the order of reading (16.3).
