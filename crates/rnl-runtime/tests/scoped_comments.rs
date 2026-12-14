//! Comment targets in partial readings, including records spliced into an enclosing circuit.

use std::collections::HashSet;

use rnl_runtime::diag::{codes, Sink};
use rnl_runtime::host::{Dialect, HostDocument, Level, LevelKind};
use rnl_runtime::per_file;
use rnl_runtime::records::{package_lines, scan_run};
use rnl_runtime::source::MemoryProvider;
use rnl_runtime::{interpret, Options};

fn add(doc: &mut HostDocument, parent: usize, mut level: Level) -> usize {
    let id = doc.levels.len();
    level.parent = Some(parent);
    doc.levels[parent].children.push(id);
    doc.levels.push(level);
    id
}

#[test]
fn scoped_comments_and_diagnostics_follow_the_levels_a_reading_gives() {
    let mut sink = Sink::new();
    let entry = "root.comment.rnl";
    let mut root = Level::new(LevelKind::File, entry, entry, entry);
    root.circuit = true;
    let root_records = r##"@RNL(type="header") { @VERSION("0.4") }
@RNL(type="comment", scope="inner", text="Marked") { @LINE {(1, 2) (3, 4)} }
@RNL(type="comment", scope="outer", anchor="#gone", text="Outer") {}
@RNL(type="comment", scope="missing", text="Missing scope") { @FOO {} }
@RNL(type="comment", text="Unscoped") { @FOO {} }
"##;
    root.records = scan_run(&package_lines(root_records), entry, &mut sink);
    let dialect = Dialect { name: "spice".into(), case_sensitive: false, ground_aliases: vec![] };
    let mut doc = HostDocument::new(root, dialect);
    let bridge = add(&mut doc, 0, Level::new(LevelKind::File, "bridge.inc", "bridge.inc", "bridge.inc"));
    let cells = add(&mut doc, bridge, Level::new(LevelKind::File, "cells.sp", "cells.sp", "cells.sp"));
    let mut outer_level = Level::new(LevelKind::Subckt, "outer", "cells.sp", "cells.sp");
    outer_level.circuit = true;
    let outer = add(&mut doc, cells, outer_level);
    let mut inner_level = Level::new(LevelKind::Subckt, "inner", "cells.sp", "cells.sp");
    inner_level.circuit = true;
    let inner = add(&mut doc, outer, inner_level);

    let mut notes = Level::new(LevelKind::File, "notes.inc", "notes.inc", "notes.inc");
    let note_records = r##"@RNL(type="comment", scope="inner", anchor="#gone", text="Missing anchor") { @FOO {} }"##;
    notes.records = scan_run(&package_lines(note_records), "notes.inc", &mut sink);
    add(&mut doc, 0, notes);
    doc.sources = vec![
        (entry.into(), root_records.into()),
        ("bridge.inc".into(), String::new()),
        ("cells.sp".into(), String::new()),
        ("notes.inc".into(), note_records.into()),
    ];

    let files = MemoryProvider::new();
    let all = Options { std: false, problems: true, ..Options::default() };
    let whole = interpret(doc.clone(), &files, &all, sink.clone());
    let mut reported = HashSet::new();
    for file in per_file::files(&doc) {
        let options = Options { only_file: Some(file.clone()), ..all.clone() };
        let part = interpret(doc.clone(), &files, &options, sink.clone());
        assert_eq!(per_file::differences(&whole, &part, &file), Vec::<String>::new(), "{file}");
        reported.extend(per_file::reported(&part));
    }
    assert!(per_file::unreported(&whole, &reported).is_empty());

    let options = Options { only_level: Some(inner), ..all };
    let part = interpret(doc, &files, &options, sink);
    assert_eq!(per_file::level_differences(&whole, &part, inner), Vec::<String>::new());
    let comments = &part.model.levels[0].comments;
    assert_eq!(comments.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["Marked", "Missing anchor"]);
    assert!(!comments[0].incomplete);
    assert!(comments[1].incomplete);
    assert_eq!(comments[0].origin, Some((0., 0.)));
    assert_eq!(comments[0].marks[0].points, [(1., 2.), (3., 4.)]);
    assert_eq!(comments[1].file, "notes.inc");
    assert!(comments[1].origin.is_none());

    // Only the inner level contributes comment hints and failed marks in this view.
    for code in [codes::COMMENT_ANCHOR_NOT_FOUND, codes::COMMENT_BODY_STATEMENT] {
        let sites: Vec<_> = part
            .diagnostics()
            .into_iter()
            .filter(|d| d.code == code)
            .map(|d| d.loc.as_ref().unwrap().file.as_str())
            .collect();
        assert_eq!(sites, ["notes.inc"]);
    }
    assert!(part.diagnostics().into_iter().all(|d| d.code != codes::COMMENT_SCOPE_NOT_FOUND));
    assert_eq!(part.failed.len(), 1);
}
