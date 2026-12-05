# The table of the solver's settings

A tool that lets its user set the solver draws its page from a table the solver gives, so that the page names no key, bound or default of its own. The same table comes from three places:

- the library: `rnl_solver::settings_table()` as Rust data, and `rnl_solve::solver_table::settings_table_json()` as JSON;
- the command line: `rnl solver-defaults --json`. Without `--json`, the defaults are RNL named parameters, without those shown only for other values of the defaults (`shown_when`);
- the solver's WebAssembly module: `rnl_settings()`, or `settings()` of its loader ([bindings/solver-wasm](../bindings/solver-wasm/README.md)).

The table describes a 0.4 level, the only version the solver solves; the check of a level (`rnl solve --check`) says what each level takes.

## Form

```json
{
  "version": 2,
  "groups": [{ "name": "layout", "what": "Layout" }],
  "settings": [
    { "key": "spacing_x", "group": "layout", "type": "integer", "min": -1, "max": 20, "default": 0,
      "in_file": true, "what": "…" }
  ],
  "objectives": [{ "name": "crowding", "what": "Nothing drawn too close, and no text over another symbol." }],
  "default_objectives": [{ "items": [{ "name": "crowding", "weight": 1 }], "tolerance": 0 }],
  "stages": [{ "name": "lines", "what": "Laying out along the signal lines" }],
  "lines_order": { "what": "The lines layout ranks the drawings it makes in this order, …",
                   "ranks": [{ "name": "complete", "what": "A drawing of the whole level made.", "fixed": true }] }
}
```

- `groups`: the groups of the settings in the order a page shows them, each with a title.
- `settings`, one for each key the solver takes, in the order of their groups:
  - `type`: `integer`, `number`, `number-or-false`, `boolean`, `string`, `choice`, `objectives` or `integers`. A page takes a type it does not know for a text box.
  - `length` and `labels`, for `integers`: how many whole numbers the array holds, and what each is, in English, for a page to name its box; `min` and `max` bound each of them.
  - `choices`, for a choice: each value with what it means.
  - `min`, `min_exclusive` (a bound the value must be above) and `max`, where the value has them. A count is at most 2^53, the integers a number of RNL holds exactly.
  - `default`: the value when nothing gives it. It is left out where there is none, as for `work` and `junction`.
  - `in_file`: whether a file may give it in SOLVER-CONFIG. A run setting, such as `limit`, is the tool's alone.
  - `what`: one line that says what it does. `false_what`, for `number-or-false`, says what `false` means.
  - `shown_when`, `required_when`: where a page shows it, and where it must be given.
  - `items` and `tolerance`, for `objectives` of other names than the objectives: the names it takes, each with a line, and `tolerance: false` where a layer takes no tolerance. The setting `lines_order` has them: its items are the ranks of `lines_order` below that are not fixed, in their order.
- `objectives`: the objectives a solve may be given, `overlaps`, `crowding`, `misleading` and `wire_over_symbol`, with what each prefers. The line layout ranks by them, layer by layer, in its `lines_order` (`rules`), its own drawings and the group tree's it starts from; the group tree ranks its arrangements by fixed layers before them, which no setting changes.
- `default_objectives`: the objectives a solve takes when none are given, layer by layer. The setting `objectives` has the same as its `default`, as text.
- `stages`: the stages of a solve's progress, as [`--progress=json`](solver-progress.md) names them, in the order of its table: `lines` is that of the line layout, `respace` that of a respace.
- `lines_order`: how the line layout ranks the drawings it makes: `what`, a line to show beside it, and `ranks`, first rank first, each with a `name`, a line, and `fixed`, whether it stays where it is whatever the settings. The ranks not fixed are one run at the end, the items of the setting `lines_order`, which turns them off, orders them and weighs them in layers.

`shown_when` and `required_when` guide a page; they refuse nothing. What a solve takes, a level at a time, is what the check of the settings says.

## What a level takes

The table says what may be given; the check says what each level takes. `rnl solve FILE --check --json` gives, for each level, every setting in effect with where it comes from (`default`, `package:NAME`, `header`, `level`, `command-line`) and `file:line` where it is written. Then come `unused`, the keys of those settings that are shown only for other values of the settings, as `shown_when` says, then the warnings and the errors, each with the `key` it is about. Without `--json` the check prints only the settings each level uses, then the warnings and the errors. A value of the file that the solver does not take is an error, with `refused`, the value left out; the solve goes on with the value before it.

A solve gives the same with its report: each level of the report of `rnl preview` has `check`, the check of that level's settings as they were before the solve, with the tool's. It is left out when the files could not be read for it. A page points at a setting by the `key` of an error there; `errors` of the report are the same as text, which a page counts.

A row goes when the solver drops its setting, as `beam` and `candidates` went with the rows layout and `layout` with the group-tree layout's choice. `version` changes when a field goes or changes its meaning: 2 since `applies` and the objectives' `implemented` went. The lines are English; their translations are kept apart from the solver.
