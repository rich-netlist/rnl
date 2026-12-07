# Independent solver protocol

The `rnl-solver-io` library encodes an independent solver's decisions as JSON and validates them against the original `LevelProblem` before writeback. The protocol's version, now 7 (`rnl_solver_io::VERSION`, which every request and result carries and both sides check), is independent of the solver executable's version.

The `rnl-solver` executable has its own version, currently `0.4.8`. It reads one input JSON document from stdin (or an explicit file) and writes one result document to stdout. Diagnostics go to stderr. Viewers continue using the solver library. Its opt-in [skeleton experiment](solver-skeleton.md) uses the same result protocol.

## Commands

```sh
rnl problem --solver-input --solver-config 'limit="work",work=20000' circuit.sp > input.json
rnl-solver input.json > result.json
rnl solve --external-solver rnl-solver --solver-config 'limit="time",seconds=10' -o solved circuit.sp
```

`rnl problem` without `--solver-input` retains its readable JSON format. That format is not a lossless transport. Machine export prints source diagnostics to stderr and refuses to emit a request when interpretation reports an error. `--previous` remains available only in the readable format.

`--external-solver` selects an executable explicitly; file and package settings cannot launch a process. Repeated `--external-arg` options each append one literal argument, without a shell. `--external-timeout` sets a positive process timeout in seconds per level (120 by default), independently of the solver's own time or work limit. A level's share of `--timeall`, when it is less than the level's own time limit, replaces that limit in the options of its input, or gives the level its seed once nothing is left; the timeout, a guard against a program that does not stop, is not lowered to the share. The host stops its directly launched process on timeout; external programs are responsible for their descendants. `--profile` observes the embedded solver and cannot be combined with an external solver.

The host invokes the external program for each level as it reads after earlier in-memory writebacks, including the existing second pass when a 0.2 file needs raising. Input and output use temporary file-backed standard streams to avoid pipe deadlocks. Responses larger than 64 MiB are rejected. A failed process, malformed response or stale input aborts the run before any solved file is written. The runtime writes valid decisions using the producer's name and version as the generated record's author. The embedded solver keeps its existing author and output bytes.

## Input envelope

An input has `format: "rnl-solver-input"`, the `version` of the protocol, now 7, and a `levels` array. Each entry contains:

- `request`: its zero-based array ordinal.
- `input`: the original problem's input digest.
- `problem`: the complete runtime `LevelProblem`.
- `options`: the caller's settings before file settings merge: `canonical`, `hints_for_low`, `safety_seconds`, `legacy_alias`, and ordered `overrides`.

Preserving explicit overrides is necessary: an explicit zero can override a nonzero file setting, while an omitted zero default cannot. Duplicate override keys are rejected. The problem's `solver_config`, by contrast, lists every value of the file's settings, and a key given in more than one place (a package, the file's header, the level) repeats, its values in that order (14.10). A solver takes per key the last value it accepts, as `SolverOptions::for_problem` does, so a refused value leaves the one before it in effect. The problem includes all typed facts and nested tables, electrical and coordinate-only pin identities, source locations, usages, text markup and layout, literal values and string units, groups, and junction settings. The codec checks indices, position and usage dependencies, finite coordinates and supported nesting depths.

Every authored wire carries a required `default_auto` boolean. It is true only for auto mode from a 0.4 WIRE or effective rewrite, independently of the containing level's version; true with another mode is rejected. Text carries optional `upright`, defaulting to true, in addition to its angle and `fix_rotate`. Hidden text retains its content and style for evaluation but contributes no drawing or collision space.

Every problem also carries required `annotations` and `existing_junctions` arrays, including when empty. An annotation retains its source and anchor identity, local graphics, style, arbitrary rotation and mirror, and dynamic coordinate text. Its nullable `object` indexes the corresponding non-electrical annotation object; null identifies a valid annotation whose anchor could not be mapped, not an empty obstacle. The annotation object follows its actual anchor through `position` and has no independent orientation or electrical pins. Solvers must evaluate its visible bounds at candidate positions and account for them in placement and routing.

Existing junctions identify points already carrying an effective use of the configured junction definition. Definition and point identity determine reuse; matching names or coordinates alone do not. Solvers reuse those anchors and avoid adding duplicate junction usages.

Every route carries a required `tree` boolean. A resolved tree retains its own members even when another route names the same net, including when newer content appears in an older drawing level. A missing flag is an error rather than an implicit whole-net request.

JSON numbers are parsed from their decimal spelling without an intermediate lossy conversion. Work counters remain integers; finite floating-point values, including negative zero, round-trip exactly. Protocol decoding has explicit nesting limits and does not change the ordinary CLI or Viewer JSON number parser.

## Result envelope

```json
{
  "format": "rnl-solver-result",
  "version": 6,
  "solver": { "name": "example-solver", "version": "1.0.0" },
  "levels": [
    {
      "request": 0,
      "level": 0,
      "input": "0123456789abcdef",
      "options": "example-settings",
      "solution": {
        "placements": [],
        "branches": [],
        "junctions": [],
        "wires": [],
        "wire_routes": []
      },
      "report": null
    }
  ]
}
```

`request` is the zero-based ordinal in the request. `level` and `input` must match that request's level number and `rnl_runtime::problem::input_digest`. The ordinal distinguishes identical levels, including those from different files. Each requested level must occur exactly once; responses may arrive in any order and the decoder restores request order. Missing, extra, duplicate or stale levels are rejected.

`options` records the effective settings used for the result's persisted hash. If the report supplies `canonical_options`, it must equal `options`. Solver-specific settings remain opaque to the transport.

## Decisions

All five solution arrays are required, including when empty.

| Array | Entry |
| --- | --- |
| `placements` | `object` index; nullable finite `x` and `y`; nullable `orient` code |
| `branches` | `at: [x, y]` and boolean `junction` |
| `junctions` | Typed point references for dots on existing points |
| `wires` | `route` index and ordered `points` |
| `wire_routes` | Authored `wire` index and ordered replacement `points` |

A wire point has one of these forms:

```json
{ "kind": "anchor", "point": { "kind": "origin", "object": 0 } }
{ "kind": "branch", "branch": 0 }
{ "kind": "bend", "at": [3.25, -7.5] }
```

Point references retain distinct `origin`, `pin`, `symbol-pin`, `pin-position` and `centre` kinds. A terminal pin carries `object`, `pin` and `terminal`; an independent pin or pin coordinate carries `object`, `pin` and `reference`. A centre carries ordered `members` recursively. The transport preserves centres even though the runtime writer cannot represent a wire through a centre; the writer reports such decisions as unsolved.

References retain `anonymous`, `name`, `number`, `generated` and `generated-number` kinds. Numbered and generated references retain each component of their `path` array, without concatenating or reparsing it. Orientations use the runtime's eight orientation names.

## Validation and writeback

Indices must refer to the original problem or to branches of this solution. A wire requires at least two points. Duplicate object placements and authored-wire rewrites are rejected. Objects without an orientation cannot receive one. Coordinates must be finite; NaN and infinity cannot become absent decisions.

An in-range pin index alone does not authorize writable text. The decoder binds terminal names and independent-pin references to that exact pin in the original problem. Electrical references and coordinate references are separate; converting an authorized electrical reference to a coordinate requires `::position`. Named symbol-pin identities are derived from the original symbol metadata with the runtime's quoting rules. Anonymous references remain unwritable and are reported by the runtime as unsolved. Result text cannot redirect an anchor to another object or inject a new RNL statement.

The runtime writes against the original problem. Result messages do not select output files or replace the original model. Callers must decode and validate the complete response before writing any files.

## Reports

`report: null` means that the solver supplied no fact report. It does not mean that all facts were satisfied or that none were satisfied. A supplied report preserves all `SolveReport` fields, including:

- Kept, failed and discarded fact indices, conflict groups, and complete/undecided flags.
- Statement hints, including source positions, usage chains and optional point identities.
- Unrouted trees and inert objectives.
- Optional `fatal_annotation`: an index in the problem's `annotations` array whose anchor or graphics could not be evaluated.
- Optional `fatal_written_wire`: an authored wire index whose default geometry could not be evaluated.
- All four work counters, the shared budget limit, admitted work and stop reason.
- Canonical replay settings, errors, warnings and notes.

A `fatal_written_wire` or `fatal_annotation` result must carry an error. Its index is checked against the original problem. The embedded solver returns an empty solution for this failure. The host preserves that level's existing generated records and skips writeback; ordinary reported constraint errors can still accompany usable decisions.

Integer work counters remain JSON integers and must be read without converting through floating-point values. Index checks and classification consistency are validated; conflict minimality and the solver's proof claims are the solver's responsibility. Time, work, seed and unlimited limits remain distinct, as do complete, time, work and safety stop reasons.

The independent executable prints the original budget observation to stderr. For a time or work run that does not hit its safety limit, the result on stdout uses consumed work as its limit, normalizes a time stop to a work stop, and records replay settings. Repeating that work budget produces identical result bytes and written files. Safety stops remain explicitly marked and do not promise replay. The library codec itself preserves all report fields without this normalization. When a third-party solver supplies `report: null`, `rnl solve` says the report was not supplied and omits fact and work counts.

## Verification

Tests compare complete native solutions, reports and written records after JSON byte round trips for all three currently supported language versions. Additional cases exercise nonempty branch and rewrite arrays, every reference variant, conflict reports, values above `2^53`, reordered identical requests, stale inputs, invalid indices, inconsistent settings, nonfinite coordinates and forged writable references.

## Version 2

Version 2 requires group `identity`, `first` and `direct` fields. These preserve repeated declarations, disabled first declarations and definition provenance when choosing a grouping tree. Version 1 programs cannot reproduce these decisions and reject version 2 requests; upgrade the independent executable together with the protocol. Result decision shapes are unchanged, but the response uses the request protocol version.

## Version 3

Version 3 adds source-version auto-wire semantics, arbitrary text angles and upright glyph layout, and fatal written-wire reporting. Version 2 executables cannot reproduce these decisions safely. Version 3 required the independent executable and its caller to be upgraded together. Result decision arrays retain their previous shapes.

## Version 4

Version 4 adds annotations, existing-junction identity, and fatal annotation reporting. Version 3 programs could silently ignore these fields in some inputs and cannot safely process them. Version 4 required the independent executable and its caller to be upgraded together. The five result decision arrays retain their previous shapes.

## Version 8

Version 8 changes no field. The setting `layout` goes, with the group tree as a layout of its own: the canonical text of the options never names it, and refuses `layout=tree`. Its `objectives` name only those the line layout ranks by, `overlaps`, `crowding`, `misleading` and `wire_over_symbol`, `crowding` by default; the group tree it starts from ranks by fixed layers before them. A program of version 7 writes the twelve default layers of before, which this one refuses, so version 7 programs and version 8 programs reject each other's requests and results.

## Version 7

Version 7 changes no field. The solver has no rows layout any more: a problem of another version than 0.4 is refused, the setting `layout` takes `"lines"` or `"tree"`, and the canonical text of the options no longer has `beam` or the budget's `candidates`, which a program of version 6 writes and this one refuses. Version 6 programs and version 7 programs reject each other's requests and results.

## Version 6

Version 6 changes no field. The options travel as their canonical text, and from this version on a text that names no layout means the line layout, the default of a 0.4 level, where it meant rows; the row layout was named, `layout=rows`. A program of version 5 would read the same text as the other layout, so version 5 programs and version 6 programs reject each other's requests and results.

## Version 5

Version 5 adds the required nullable `report.skeleton` field. For `layout="lines"` it carries the final group tables, typed lines, route identities, and whether the tree layout was used as a fallback. Table cuts contain `columns + 1` x coordinates and `rows + 1` y coordinates; item spans are half-open index pairs. Line coordinates must be finite and axes are 0 or 1. A line's optional `tree` and each tree's `route` index refer to the original input routes. These fields are descriptive and never grant permission to rewrite source objects.

Version 4 programs reject version 5 requests. Upgrade the independent executable with the protocol; the linked solver remains available to native and browser callers. The input model itself is unchanged from version 4.

## Positions of generated junction usages

In 0.4, a configured junction definition creates usages with their own points. After the backend returns, the CLI derives coordinate candidates from the expanded definition and verifies the complete candidate record through normal interpretation. Coordinates already fixed by the definition or by applicable rules are preserved; only free axes receive generated PLACE statements. Existing geometry, identities and retained facts must survive, and all new or changed facts must hold in the resulting drawing at both the runtime and effective solver tolerance.

Original references are mapped through the runtime's generated-record identity mapping. Reified usages must retain their definitions, parameters and role members. Their former local collections can change when the generation rules run again, so every first-pass kept fact is proved against the final drawing rather than requiring the same expanded fact-list entry. Unknown or false retained facts still reject the writeback.

A rule-created usage that remains implicit is matched only when its source, parameters, priority, parent and typed role members identify one counterpart. Original junction targets use the same runtime mapping for their owners and preserve the physical pin and its subobject reference when the owner is written under a name.

A constraint already dropped or deferred in the baseline may keep that unchanged outcome. Newly introduced dropped or deferred constraints still have to hold in the drawing; an existing unresolved outcome never excuses a new conflict or an unproved kept fact.

This completion phase charges its candidate records to one budget of work for the whole level ([budgets](solver-budgets.md)): a quarter of the level's limit, each trial charged by the size of the level's file it reads back, the first trial not charged. Each attempt first reads the record without new dots back in full (a baseline) and checks that the first-pass placements survived; an attempt that fails there ends before its first trial and is charged nothing. The phase first tries all the dots together. If that fails, it reads the record with no dot once more, outside the budget, and then tries the dots one at a time, in order, each beside those kept before it, each with a baseline of its own and its trials charged to what is left. Once the budget refuses a trial, the dots not yet tried are not written, for the work. The report gives the work taken, which `--junction-work` replays. Each record containing numbered references first passes through normal writer finalization, which requires an additional interpretation to calculate its numbering check. Validation compares actual drawn coordinates, including following text, rather than requiring redundant fixed slots. It does not invoke the backend again. Its trial count and elapsed time, including numbering preparation, are reported separately from the backend's time/work budget. There are three outcomes:

- every dot is placed, and the level is written with all of them;
- some dots are placed: the level is written with those, and the report names each dot left out with why, such as no candidate verified, the bound on trials reached, or no time left;
- the record without any dot does not read back as it was solved: the run stops with an error and writes no file.

A custom configuration for which no candidate can be verified for a dot is reported as unresolved for that dot.

Numbering preparation uses the same explicit file-format overrides and package discovery context as the original solve. Inserting a file header is accounted for when mapping authored source locations. A changed header sharing a physical line with another record is conservatively refused because its column locations cannot be safely inferred.

A result that creates configured junction usages requires a retained-fact report. A third-party result with `report: null` remains usable when this completion is unnecessary; otherwise the host refuses that writeback rather than guessing which facts the producer retained. Lower-level users of `write_record` receive junction statement spans and original point identities in `Written.junctions`; they must complete the new usages before treating the record as a finished layout.
