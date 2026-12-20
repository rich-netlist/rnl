//! Phase 2 integration tests covering contextual Provider resolution, scoped and multi-version
//! subcircuit bindings with isolated block symbols, package redirection and same-document content
//! conflict detection, per-file PATH Auto Include + catalog hints + leaf suppression, ReadingCache
//! invalidation, and full Provider wrapper forwarding.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet};

use rnl_manifest::{IncludeRedirectTarget, IncludeRule, OrderedMap, PackageRule};
use rnl_runtime::diag::{codes, Sink};
use rnl_runtime::host::{Binding, LevelKind};
use rnl_runtime::source::{FilePool, Layered, MemoryProvider, Provider, RedirectedInclude};
use rnl_runtime::Options;
use rnl_view::{
    build, build_file, build_file_cached, outline, outline_cached, BuildContext, BuildOptions, LibraryIndex,
    LibraryProvider, ReadingCache, RequestBinding, RequestBindingCandidate, RequestPathEntry,
};

fn inc_to(to: &str) -> IncludeRedirectTarget {
    IncludeRedirectTarget { to: to.into(), section: None }
}

fn header_04() -> &'static str {
    "* @RNL(type=\"header\") { @VERSION(\"0.4\") }\n"
}

fn sym_pkg(pkg_name: &str, sym_name: &str, pins: &[(&str, f64)], tag: &str) -> String {
    let mut body = String::new();
    for (p, x) in pins {
        body.push_str(&format!("({x}, 0) @PIN(terminal=\"{p}\"); "));
    }
    body.push_str(&format!("(0, 0) @TEXT(\"{tag}\")"));
    format!(
        "@RNL(type=\"header\") {{\n  @VERSION(\"0.4\");\n  @PACKAGE(name=\"{pkg_name}\", version=\"1.0\")\n}}\n\
         @RNL {{\n  ${sym_name} = @DEFINE-SYMBOL(box=[-4, -2, 4, 2]) {{ {body} }}\n}}\n"
    )
}

#[test]
fn same_master_bound_differently_across_files_isolates_ports_and_symbols() {
    let files = MemoryProvider::new()
        .with(
            "/w/top.sp",
            &format!("* top\n{}.include \"a.sp\"\n.include \"b.sp\"\n.end\n", header_04()),
        )
        .with(
            "/w/a.sp",
            &format!(
                "* a\n{}.subckt wrap_a p1 p2\n* @RNL {{ #X1 @PLACE(0, 0); #X1:in @ASSERT-TERMINAL(net=\"p1\"); #X1:out @ASSERT-TERMINAL(net=\"p2\") }}\nX1 p1 p2 AMP\n.ends\n",
                header_04()
            ),
        )
        .with(
            "/w/b.sp",
            &format!(
                "* b\n{}.subckt wrap_b p1 p2 p3\n* @RNL {{ #X2 @PLACE(0, 0); #X2:in @ASSERT-TERMINAL(net=\"p1\"); #X2:out @ASSERT-TERMINAL(net=\"p2\"); #X2:bias @ASSERT-TERMINAL(net=\"p3\") }}\nX2 p1 p2 p3 AMP\n.ends\n",
                header_04()
            ),
        )
        .with("/lib/amp2.scs", "simulator lang=spectre\nsubckt amp2 (in out)\nR1 (in out) resistor r=1k\nends amp2\n")
        .with(
            "/lib/amp3.scs",
            "simulator lang=spectre\nsubckt amp3 (in out bias)\nR1 (in out) resistor r=1k\nends amp3\n",
        )
        .with("/sym/amp2.rnl", &sym_pkg("sym-amp2", "amp2", &[("in", -2.0), ("out", 2.0)], "SYM_A2"))
        .with("/sym/amp3.rnl", &sym_pkg("sym-amp3", "amp3", &[("in", -3.0), ("out", 3.0), ("bias", 0.0)], "SYM_B3"));

    let mut opts = BuildOptions { svg: true, ..BuildOptions::default() };
    opts.runtime.bindings = vec![
        Binding {
            name: "AMP".into(),
            from: Some("/w/a.sp".into()),
            entry: "/lib/amp2.scs".into(),
            definition: "amp2".into(),
            symbol: Some("/sym/amp2.rnl".into()),
            ..Binding::default()
        },
        Binding {
            name: "AMP".into(),
            from: Some("/w/b.sp".into()),
            entry: "/lib/amp3.scs".into(),
            definition: "amp3".into(),
            symbol: Some("/sym/amp3.rnl".into()),
            ..Binding::default()
        },
    ];

    let doc = build("/w/top.sp", &files, &opts).expect("build succeeds");
    assert!(
        doc.diagnostics.iter().all(|d| d.severity != "error" && d.code != codes::VIEW_BINDING_PORTS.number()),
        "unexpected diagnostics: {:?}",
        doc.diagnostics
    );

    let lv_a = doc.levels.iter().find(|l| l.title == "wrap_a").expect("wrap_a");
    let lv_b = doc.levels.iter().find(|l| l.title == "wrap_b").expect("wrap_b");
    let child_a = lv_a.children.iter().find(|c| c.instance == "X1").expect("X1");
    let child_b = lv_b.children.iter().find(|c| c.instance == "X2").expect("X2");
    assert_eq!(child_a.bound.as_ref().unwrap().entry, "/lib/amp2.scs");
    assert_eq!(child_a.bound.as_ref().unwrap().definition, "amp2");
    assert_eq!(child_a.bound.as_ref().unwrap().symbol.as_deref(), Some("/sym/amp2.rnl"));
    assert_eq!(child_b.bound.as_ref().unwrap().entry, "/lib/amp3.scs");
    assert_eq!(child_b.bound.as_ref().unwrap().definition, "amp3");
    assert_eq!(child_b.bound.as_ref().unwrap().symbol.as_deref(), Some("/sym/amp3.rnl"));

    // Verify rendered SVGs carry distinct bound symbols and never cross-contaminate.
    let svg_a = lv_a.svg.as_deref().expect("svg for wrap_a");
    let svg_b = lv_b.svg.as_deref().expect("svg for wrap_b");
    assert!(svg_a.contains("SYM_A2") && !svg_a.contains("SYM_B3"), "wrap_a svg leaked symbol: {svg_a}");
    assert!(svg_b.contains("SYM_B3") && !svg_b.contains("SYM_A2"), "wrap_b svg leaked symbol: {svg_b}");
}

#[test]
fn bound_instance_without_symbol_does_not_inherit_shadowed_local_block_symbol() {
    let files = MemoryProvider::new()
        .with(
            "/w/top.sp",
            &format!(
                "* top\n{}\
                 .subckt amp in out\n\
                 * @RNL {{ $loc = @DEFINE-SYMBOL(box=[-2, -1, 2, 1]) {{ (-2, 0) @PIN(terminal=\"in\"); (2, 0) @PIN(terminal=\"out\"); (0, 0) @TEXT(\"LOCAL_SYM\") }}; # @SET-SYMBOL $loc }}\n\
                 R1 in out 1k\n\
                 .ends\n\
                 * @RNL {{ #X1 @PLACE(0, 0) }}\n\
                 X1 a b amp\n\
                 .end\n",
                header_04()
            ),
        )
        .with("/lib/ext_amp.sp", "* ext\n.subckt ext_amp p n\nR1 p n 2k\n.ends\n");

    let mut opts = BuildOptions { svg: true, ..BuildOptions::default() };
    opts.runtime.bindings = vec![Binding {
        name: "amp".into(),
        from: None,
        entry: "/lib/ext_amp.sp".into(),
        definition: "ext_amp".into(),
        symbol: None,
        ..Binding::default()
    }];

    let doc = build("/w/top.sp", &files, &opts).expect("build succeeds");
    let top_svg = doc.levels[0].svg.as_deref().expect("top svg");
    assert!(!top_svg.contains("LOCAL_SYM"), "bound instance without symbol inherited shadowed local symbol");
    assert!(doc.diagnostics.iter().any(|d| d.code == codes::VIEW_BINDING_SHADOWS.number()));
}

#[test]
fn format2_document_wide_binding_applies_in_included_files_and_file_scoped_wins() {
    let files = MemoryProvider::new()
        .with(
            "/w/top.sp",
            &format!(
                "* top\n{}.include \"sub/child.sp\"\n.include \"sub/special.sp\"\nX0 a b AMP\n.end\n",
                header_04()
            ),
        )
        .with("/w/sub/child.sp", ".subckt child_blk x y\nX1 x y AMP\n.ends\n")
        .with("/w/sub/special.sp", ".subckt spec_blk x y z\nX2 x y z AMP\n.ends\n")
        .with("/lib/default_amp.sp", "* def\n.subckt amp_def a b\nR1 a b 1k\n.ends\n")
        .with("/lib/special_amp.sp", "* spec\n.subckt amp_spec a b c\nR1 a b 1k\n.ends\n");

    let mut opts = BuildOptions::default();
    opts.runtime.bindings = vec![
        // Document-wide binding (Format 2 unit-level `uses`)
        Binding {
            name: "AMP".into(),
            from: None,
            entry: "/lib/default_amp.sp".into(),
            definition: "amp_def".into(),
            ..Binding::default()
        },
        // File-scoped binding with different case in SPICE: must still beat document-wide for special.sp
        Binding {
            name: "amp".into(),
            from: Some("/w/sub/special.sp".into()),
            entry: "/lib/special_amp.sp".into(),
            definition: "amp_spec".into(),
            ..Binding::default()
        },
    ];

    let doc = build("/w/top.sp", &files, &opts).expect("build succeeds");
    assert!(doc.diagnostics.iter().all(|d| d.severity != "error"), "{:?}", doc.diagnostics);

    let top_x0 = doc.levels[0].children.iter().find(|c| c.instance == "X0").unwrap();
    let child_x1 = &doc.levels.iter().find(|l| l.title == "child_blk").unwrap().children[0];
    let spec_x2 = &doc.levels.iter().find(|l| l.title == "spec_blk").unwrap().children[0];

    assert_eq!(top_x0.bound.as_ref().unwrap().definition, "amp_def");
    assert_eq!(child_x1.bound.as_ref().unwrap().definition, "amp_def");
    assert_eq!(spec_x2.bound.as_ref().unwrap().definition, "amp_spec");
}

#[test]
fn multi_version_subckt_binding_exposes_ordered_bound_candidates_lazily() {
    struct TrackingProvider {
        inner: MemoryProvider,
        reads: RefCell<Vec<String>>,
    }
    impl Provider for TrackingProvider {
        fn read(&self, path: &str) -> Option<String> {
            self.reads.borrow_mut().push(path.to_string());
            self.inner.read(path)
        }
    }

    // Notice `/lib/amp_pex.sp` is deliberately absent from `inner`: lazy multi-version bindings
    // must NOT read non-primary candidates during parent build.
    let provider = TrackingProvider {
        inner: MemoryProvider::new()
            .with("/w/top.sp", &format!("* top\n{}X1 a b AMP\n.end\n", header_04()))
            .with("/lib/amp_sch.sp", "* sch\n.subckt amp_sch in out\nR1 in out 1k\n.ends\n"),
        reads: RefCell::new(Vec::new()),
    };

    let req_binding = RequestBinding {
        name: "AMP".into(),
        from: Some("/w/top.sp".into()),
        entry: "/lib/amp_sch.sp".into(),
        definition: "amp_sch".into(),
        symbol: None,
        label: Some("schematic".into()),
        candidates: vec![
            RequestBindingCandidate {
                entry: "/lib/amp_sch.sp".into(),
                definition: "amp_sch".into(),
                symbol: None,
                label: Some("schematic".into()),
            },
            RequestBindingCandidate {
                entry: "/lib/amp_pex.sp".into(),
                definition: "amp_pex".into(),
                symbol: None,
                label: Some("PEX (RC)".into()),
            },
        ],
    };

    let mut opts = BuildOptions::default();
    opts.runtime.bindings = vec![Binding::from(req_binding)];

    let doc = build("/w/top.sp", &provider, &opts).expect("build succeeds");
    assert!(doc.diagnostics.iter().all(|d| d.severity != "error"), "{:?}", doc.diagnostics);
    let x1 = &doc.levels[0].children[0];
    assert_eq!(x1.bound.as_ref().unwrap().label.as_deref(), Some("schematic"));
    assert_eq!(x1.bound_candidates.len(), 2);
    assert_eq!(x1.bound_candidates[0].entry, "/lib/amp_sch.sp");
    assert_eq!(x1.bound_candidates[1].entry, "/lib/amp_pex.sp");
    assert_eq!(x1.bound_candidates[1].label.as_deref(), Some("PEX (RC)"));

    let fr = build_file("/w/top.sp", "top.sp", &provider, &opts).expect("build_file succeeds");
    assert_eq!(fr.children[0].bound_candidates.len(), 2);
    assert_eq!(fr.children[0].bound_candidates[1].definition, "amp_pex");

    assert!(
        !provider.reads.borrow().iter().any(|p| p.contains("amp_pex")),
        "non-primary candidate was eagerly read: {:?}",
        provider.reads.borrow()
    );
}

#[test]
fn include_redirect_with_separators_section_rewrite_section_drop_and_cycle_check() {
    // 1. Separator-containing include path + section rewrite + wildcard + section drop (null)
    let mut top_inc = BTreeMap::new();
    top_inc.insert("../legacy/old.sp".into(), IncludeRule::Direct(inc_to("/patch/new.sp")));
    let mut corner_sections = OrderedMap::new();
    corner_sections
        .insert("tt".into(), IncludeRedirectTarget { to: "/pdk/v2.sp".into(), section: Some(Some("tt_nom".into())) });
    corner_sections.insert("flat".into(), IncludeRedirectTarget { to: "/pdk/flat.sp".into(), section: Some(None) });
    corner_sections.insert("*".into(), inc_to("/pdk/v2.sp"));
    top_inc.insert("corners.sp".into(), IncludeRule::Sections { sections: corner_sections });

    let ctx = BuildContext {
        files: BTreeMap::from([
            (
                "/w/top.sp".into(),
                format!(
                    "* top\n{}\
                     .include \"../legacy/old.sp\"\n\
                     .lib \"corners.sp\" tt\n\
                     .lib \"corners.sp\" ss\n\
                     .lib \"corners.sp\" flat\n\
                     .end\n",
                    header_04()
                ),
            ),
            ("/patch/new.sp".into(), ".subckt from_patch a b\nR1 a b 1k\n.ends\n".into()),
            (
                "/pdk/v2.sp".into(),
                ".lib tt_nom\n.subckt from_tt_nom a b\nR1 a b 1k\n.ends\n.endl tt_nom\n\
                 .lib ss\n.subckt from_ss a b\nR1 a b 1k\n.ends\n.endl ss\n"
                    .into(),
            ),
            ("/pdk/flat.sp".into(), ".subckt from_flat a b\nR1 a b 1k\n.ends\n".into()),
        ]),
        include_redirects: BTreeMap::from([("/w/top.sp".into(), top_inc)]),
        ..BuildContext::default()
    };

    let opened = ctx.open(&BTreeMap::new());
    let mut sink = Sink::new();
    let doc = rnl_view::read_host("/w/top.sp", None, &opened, &mut sink).expect("read_host");
    assert!(doc.subckt("from_patch").is_some(), "separator include redirect failed");
    assert!(doc.subckt("from_tt_nom").is_some(), "section rewrite failed");
    assert!(doc.subckt("from_ss").is_some(), "wildcard section passthrough failed");
    assert!(doc.subckt("from_flat").is_some(), "section drop (null) failed");
    assert_eq!(
        sink.all().iter().filter(|d| d.code == codes::HOST_INCLUDE_REDIRECTED).count(),
        4,
        "expected 4 redirect hints: {:?}",
        sink.all()
    );
    // Verify recorded File Level.section matches effective rewritten/dropped sections.
    let v2_sections: Vec<Option<&str>> = doc
        .levels
        .iter()
        .filter(|l| l.kind == LevelKind::File && l.path == "/pdk/v2.sp")
        .map(|l| l.section.as_deref())
        .collect();
    assert_eq!(v2_sections, vec![Some("tt_nom"), Some("ss")]);
    let flat_level =
        doc.levels.iter().find(|l| l.kind == LevelKind::File && l.path == "/pdk/flat.sp").expect("flat level");
    assert_eq!(flat_level.section, None);

    // 2. Redirect target missing must NOT fall back to original path.
    let no_fallback = BuildContext {
        files: BTreeMap::from([
            ("/w/top.sp".into(), "* top\n.include \"orig.sp\"\n.end\n".into()),
            ("/w/orig.sp".into(), ".subckt should_not_load a b\n.ends\n".into()),
        ]),
        include_redirects: BTreeMap::from([(
            "/w/top.sp".into(),
            BTreeMap::from([("orig.sp".into(), IncludeRule::Direct(inc_to("/w/missing.sp")))]),
        )]),
        ..BuildContext::default()
    };
    let opened = no_fallback.open(&BTreeMap::new());
    let mut sink = Sink::new();
    let doc = rnl_view::read_host("/w/top.sp", None, &opened, &mut sink).expect("read_host");
    assert!(doc.subckt("should_not_load").is_none());
    assert!(sink.all().iter().any(|d| d.code == codes::HOST_INCLUDE_NOT_FOUND));

    // 3. Cycle detection uses effective redirected (path, section).
    let cycle_ctx = BuildContext {
        files: BTreeMap::from([("/w/a.sp".into(), "* a\n.lib \"b.sp\" tt\n.end\n".into())]),
        include_redirects: BTreeMap::from([(
            "/w/a.sp".into(),
            BTreeMap::from([(
                "b.sp".into(),
                IncludeRule::Direct(IncludeRedirectTarget { to: "/w/a.sp".into(), section: Some(None) }),
            )]),
        )]),
        ..BuildContext::default()
    };
    let opened = cycle_ctx.open(&BTreeMap::new());
    let mut sink = Sink::new();
    let _ = rnl_view::read_host("/w/a.sp", None, &opened, &mut sink).expect("read_host");
    assert!(
        sink.all().iter().any(|d| d.code == codes::HOST_INCLUDE_CYCLE),
        "expected cycle on effective redirected (path, section): {:?}",
        sink.all()
    );
}

#[test]
fn base_dir_resolves_relative_includes_veriloga_and_package_path() {
    let ctx = BuildContext {
        files: BTreeMap::from([
            (
                "/virtual/unit_entry.scs".into(),
                "// @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"mypkg\", path=\"pkg/mypkg.rnl\") }\n\
                 simulator lang=spectre\n\
                 include \"helper.scs\"\n\
                 ahdl_include \"model.va\"\n\
                 X1 (a b) helper\n"
                    .into(),
            ),
            ("/real/dir/helper.scs".into(), "subckt helper (p n)\nR1 (p n) resistor r=1k\nends helper\n".into()),
            (
                "/real/dir/model.va".into(),
                "module va_res(p, n);\ninout p, n;\nelectrical p, n;\nendmodule\n".into(),
            ),
            (
                "/real/dir/pkg/mypkg.rnl".into(),
                "* @RNL(type=\"header\") { @VERSION(\"0.4\"); @PACKAGE(name=\"mypkg\", version=\"1.0\") }\n".into(),
            ),
        ]),
        base_dirs: BTreeMap::from([("/virtual/unit_entry.scs".into(), "/real/dir".into())]),
        ..BuildContext::default()
    };

    let opened = ctx.open(&BTreeMap::new());
    let out = outline("/virtual/unit_entry.scs", &opened, &BuildOptions::default()).expect("outline");
    assert!(out.missing.is_empty(), "outline missed files despite base_dir: {:?}", out.missing);
    assert!(out.levels.iter().any(|l| l.title == "va_res" && l.kind == "module"));
    let doc = build("/virtual/unit_entry.scs", &opened, &BuildOptions::default()).expect("build");
    assert!(doc.diagnostics.iter().all(|d| d.severity != "error"), "{:?}", doc.diagnostics);
    assert!(doc.levels.iter().any(|l| l.title == "helper"));
}

#[test]
fn package_redirect_precedence_no_fallback_inline_wins_and_same_doc_conflict() {
    let pkg_a = sym_pkg("pdk", "dev_a", &[("p", -2.0), ("n", 2.0)], "PKG_A");
    let pkg_b = sym_pkg("pdk", "dev_b", &[("p", -2.0), ("n", 2.0)], "PKG_B");
    let pkg_wrong = sym_pkg("other-pkg", "dev_x", &[("p", -2.0), ("n", 2.0)], "WRONG");

    // 1. Package redirect beats path= and directory search; inline body still wins over redirect.
    let ctx = BuildContext {
        files: BTreeMap::from([
            (
                "/w/top.sp".into(),
                "* top\n\
                 * @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"pdk\", version=\"1.0\", path=\"ignored.rnl\"); @USE-PACKAGE(name=\"inl\") { $my_s = @DEFINE-SYMBOL(box=[-2, -1, 2, 1]) { (-2, 0) @PIN(terminal=\"p\"); (2, 0) @PIN(terminal=\"n\"); (0, 0) @TEXT(\"INLINE_WIN\") } } }\n\
                 * @RNL { #R1 @PLACE(0, 0); #R1 @SET-SYMBOL $dev_a; #R2 @PLACE(10, 0); #R2 @SET-SYMBOL $my_s }\n\
                 R1 a b 1k\n\
                 R2 b 0 1k\n\
                 .end\n"
                    .into(),
            ),
            ("/w/ignored.rnl".into(), pkg_b.clone()),
            ("/redir/pdk_v1.rnl".into(), pkg_a.clone()),
            ("/redir/bad_inl.rnl".into(), pkg_wrong.clone()),
        ]),
        package_redirects: BTreeMap::from([(
            "/w/top.sp".into(),
            BTreeMap::from([
                ("pdk".into(), PackageRule::Direct { to: "/redir/pdk_v1.rnl".into() }),
                // Attempt to redirect an inline package: inline body must stay highest priority!
                ("inl".into(), PackageRule::Direct { to: "/redir/bad_inl.rnl".into() }),
            ]),
        )]),
        ..BuildContext::default()
    };
    let opened = ctx.open(&BTreeMap::new());
    let doc = build("/w/top.sp", &opened, &BuildOptions::default()).expect("build");
    assert!(doc.diagnostics.iter().all(|d| d.severity != "error"), "{:?}", doc.diagnostics);
    assert!(doc.diagnostics.iter().any(|d| d.code == codes::PACKAGE_REDIRECTED.number()));

    // 2. Redirect failure must NOT fall back to package_dirs even when a valid package sits there.
    let fail_ctx = BuildContext {
        files: BTreeMap::from([
            (
                "/w/top.sp".into(),
                "* top\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"pdk\", version=\"1.0\") }\nR1 a b 1k\n.end\n"
                    .into(),
            ),
            ("/pkgs/pdk.rnl".into(), pkg_a.clone()),
            ("/redir/wrong.rnl".into(), pkg_wrong.clone()),
        ]),
        package_dirs: vec!["/pkgs".into()],
        package_redirects: BTreeMap::from([(
            "".into(),
            BTreeMap::from([("pdk".into(), PackageRule::Direct { to: "/redir/wrong.rnl".into() })]),
        )]),
        ..BuildContext::default()
    };
    let opened = fail_ctx.open(&BTreeMap::new());
    let doc = build("/w/top.sp", &opened, &BuildOptions::default()).expect("build");
    assert!(
        doc.diagnostics.iter().any(|d| d.code == codes::PACKAGE_REDIRECT_FAILED.number()),
        "expected PACKAGE_REDIRECT_FAILED without fallback: {:?}",
        doc.diagnostics
    );

    // 3. Same-document (name, version) resolving to different content across two files reports conflict.
    let conflict_ctx = BuildContext {
        files: BTreeMap::from([
            (
                "/w/top.sp".into(),
                "* top\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"pdk\", version=\"1.0\") }\n.include \"sub.sp\"\nR1 a b 1k\n.end\n"
                    .into(),
            ),
            (
                "/w/sub.sp".into(),
                "* sub\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"pdk\", version=\"1.0\") }\n.subckt s p n\nR2 p n 1k\n.ends\n"
                    .into(),
            ),
            ("/p1/pdk.rnl".into(), pkg_a.clone()),
            ("/p2/pdk.rnl".into(), pkg_b.clone()),
        ]),
        package_redirects: BTreeMap::from([
            ("/w/top.sp".into(), BTreeMap::from([("pdk".into(), PackageRule::Direct { to: "/p1/pdk.rnl".into() })])),
            ("/w/sub.sp".into(), BTreeMap::from([("pdk".into(), PackageRule::Direct { to: "/p2/pdk.rnl".into() })])),
        ]),
        ..BuildContext::default()
    };
    let opened = conflict_ctx.open(&BTreeMap::new());
    let doc = build("/w/top.sp", &opened, &BuildOptions::default()).expect("build");
    assert!(
        doc.diagnostics.iter().any(|d| d.code == codes::PACKAGE_CONTENT_CONFLICT.number()),
        "expected PACKAGE_CONTENT_CONFLICT: {:?}",
        doc.diagnostics
    );

    // 3b. Same-document (name, version) resolving to different content via per-file package PATHs also conflicts.
    let path_conflict_ctx = BuildContext {
        files: BTreeMap::from([
            (
                "/w/top.sp".into(),
                "* top\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"pdk\", version=\"1.0\") }\n.include \"sub.sp\"\nR1 a b 1k\n.end\n"
                    .into(),
            ),
            (
                "/w/sub.sp".into(),
                "* sub\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"pdk\", version=\"1.0\") }\n.subckt s p n\nR2 p n 1k\n.ends\n"
                    .into(),
            ),
            ("/p1/pdk.rnl".into(), pkg_a),
            ("/p2/pdk.rnl".into(), pkg_b),
        ]),
        file_paths: BTreeMap::from([
            ("/w/top.sp".into(), vec![RequestPathEntry::new("/p1")]),
            ("/w/sub.sp".into(), vec![RequestPathEntry::new("/p2")]),
        ]),
        ..BuildContext::default()
    };
    let opened = path_conflict_ctx.open(&BTreeMap::new());
    let doc = build("/w/top.sp", &opened, &BuildOptions::default()).expect("build");
    assert!(
        doc.diagnostics.iter().any(|d| d.code == codes::PACKAGE_CONTENT_CONFLICT.number()),
        "expected PACKAGE_CONTENT_CONFLICT across per-file PATHs: {:?}",
        doc.diagnostics
    );

    // 4. Outline pre-reads redirected packages so an unfetched redirected package appears in `missing`.
    let missing_ctx = BuildContext {
        files: BTreeMap::from([(
            "/w/top.sp".into(),
            "* top\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"pdk\", version=\"1.0\") }\nR1 a b 1k\n.end\n"
                .into(),
        )]),
        package_redirects: BTreeMap::from([(
            "/w/top.sp".into(),
            BTreeMap::from([("pdk".into(), PackageRule::Direct { to: "/remote/pdk.rnl".into() })]),
        )]),
        ..BuildContext::default()
    };
    let opened = missing_ctx.open(&BTreeMap::new());
    let out = outline("/w/top.sp", &opened, &BuildOptions::default()).expect("outline");
    assert!(
        out.missing.iter().any(|m| m == "/remote/pdk.rnl"),
        "outline should list unfetched redirected package in missing: {:?}",
        out.missing
    );

    // 5. `@USE-ALIASES`, package header `reference`, and implicit `rnl-std-all` all honor `redirect_package`.
    let alias_pkg = "@RNL(type=\"header\") { @VERSION(\"0.4\"); @PACKAGE(name=\"my-alias\", version=\"1.0\"); @ALIAS(alias=\"@PUT\", original=\"@PLACE\") }\n";
    let child_pkg = sym_pkg("child-pkg", "c_sym", &[("p", -1.0), ("n", 1.0)], "CHILD_REF");
    let std_pkg = "@RNL(type=\"header\") { @VERSION(\"0.4\"); @PACKAGE(name=\"rnl-std-all\", version=\"1.0\"); @USE-PACKAGE(name=\"child-pkg\", version=\"1.0\") }\n";
    let all_pkg_ctx = BuildContext {
        files: BTreeMap::from([
            (
                "/w/top.sp".into(),
                "* top\n\
                 * @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-ALIASES(name=\"my-alias\", version=\"1.0\") }\n\
                 * @RNL { #R1 @PUT(0, 0); #R1 @SET-SYMBOL $c_sym }\n\
                 R1 a b 1k\n\
                 .end\n"
                    .into(),
            ),
            ("/redir/alias.rnl".into(), alias_pkg.into()),
            ("/redir/std.rnl".into(), std_pkg.into()),
            ("/redir/child.rnl".into(), child_pkg),
        ]),
        package_redirects: BTreeMap::from([
            (
                "/w/top.sp".into(),
                BTreeMap::from([
                    ("my-alias".into(), PackageRule::Direct { to: "/redir/alias.rnl".into() }),
                    ("rnl-std-all".into(), PackageRule::Direct { to: "/redir/std.rnl".into() }),
                ]),
            ),
            (
                "/redir/std.rnl".into(),
                BTreeMap::from([("child-pkg".into(), PackageRule::Direct { to: "/redir/child.rnl".into() })]),
            ),
        ]),
        ..BuildContext::default()
    };
    let opened = all_pkg_ctx.open(&BTreeMap::new());
    let mut std_opts = BuildOptions { svg: true, ..BuildOptions::default() };
    std_opts.runtime.include_std = true;
    let doc = build("/w/top.sp", &opened, &std_opts).expect("build with redirected alias/std/ref");
    assert!(doc.diagnostics.iter().all(|d| d.severity != "error"), "{:?}", doc.diagnostics);
    assert!(doc.levels[0].svg.as_deref().unwrap_or("").contains("CHILD_REF"));
    assert_eq!(
        doc.diagnostics.iter().filter(|d| d.code == codes::PACKAGE_REDIRECTED.number()).count(),
        2,
        "expected 2 document-level package-redirected hints (alias, rnl-std-all): {:?}",
        doc.diagnostics
    );
    let interp = rnl_view::interpret("/w/top.sp", None, &opened, &std_opts.runtime).expect("interpret");
    assert_eq!(
        interp.sink.all().iter().filter(|d| d.code == codes::PACKAGE_REDIRECTED).count(),
        3,
        "expected all 3 package-redirected hints in full sink (including package reference): {:?}",
        interp.sink.all()
    );
}

#[test]
fn auto_include_leaves_suppression_per_file_path_isolation_conflict_and_catalog() {
    // 1. `leaves` suppresses Auto Include even when the subcircuit exists in the Library pool.
    let leaves_ctx = BuildContext {
        files: BTreeMap::from([
            ("/w/top.sp".into(), "* top\nX1 a b nch_dev\nX2 a b amp\n.end\n".into()),
            ("/pool/nch.sp".into(), ".subckt nch_dev d g\nR1 d g 1k\n.ends\n".into()),
            ("/pool/amp.sp".into(), ".subckt amp p n\nR1 p n 1k\n.ends\n".into()),
        ]),
        pool: vec!["/pool/nch.sp".into(), "/pool/amp.sp".into()],
        auto_include: true,
        ..BuildContext::default()
    };
    let opened = leaves_ctx.open(&BTreeMap::new());
    let mut opts = BuildOptions::default();
    opts.runtime.leaves = vec!["nch_dev".into()];
    let doc = build("/w/top.sp", &opened, &opts).expect("build");
    assert!(doc.levels.iter().any(|l| l.title == "amp"), "non-leaf should be auto-included");
    assert!(doc.levels.iter().all(|l| l.title != "nch_dev"), "leaf must suppress Auto Include");

    // 2. Per-file PATH isolation (single caller resolves cleanly without seeing another file's private PATH).
    let isolated_ctx = BuildContext {
        files: BTreeMap::from([
            ("/w/top.sp".into(), "* top\n.include \"a.sp\"\n.include \"b.sp\"\n.end\n".into()),
            ("/w/a.sp".into(), ".subckt wrap_a p n\nX1 p n CELL\n.ends\n".into()),
            ("/w/b.sp".into(), ".subckt wrap_b p n\nR1 p n 1k\n.ends\n".into()),
            ("/dir_a/cell.sp".into(), ".subckt CELL p n\nR1 p n 1k\n.ends\n".into()),
            ("/dir_b/cell.sp".into(), ".subckt CELL p n\nR1 p n 2k\n.ends\n".into()),
        ]),
        file_paths: BTreeMap::from([
            ("/w/a.sp".into(), vec![RequestPathEntry::new("/dir_a")]),
            ("/w/b.sp".into(), vec![RequestPathEntry::new("/dir_b")]),
        ]),
        auto_include: true,
        ..BuildContext::default()
    };
    let opened = isolated_ctx.clone().open(&BTreeMap::new());
    let doc = build("/w/top.sp", &opened, &BuildOptions::default()).expect("build");
    assert!(doc.diagnostics.iter().all(|d| d.severity != "error"), "{:?}", doc.diagnostics);
    assert!(doc.files.iter().any(|f| f.path == "/dir_a/cell.sp"));
    assert!(doc.files.iter().all(|f| f.path != "/dir_b/cell.sp"));

    // 3. Cross-file PATH conflict when BOTH files instantiate CELL via different per-file PATHs.
    let mut conflict_ctx = isolated_ctx.clone();
    conflict_ctx.files.insert("/w/b.sp".into(), ".subckt wrap_b p n\nX2 p n CELL\n.ends\n".into());
    let opened = conflict_ctx.open(&BTreeMap::new());
    let doc = build("/w/top.sp", &opened, &BuildOptions::default()).expect("build");
    assert!(
        doc.diagnostics.iter().any(|d| d.code == codes::VIEW_AUTOINCLUDE_PATH_CONFLICT.number()),
        "expected VIEW_AUTOINCLUDE_PATH_CONFLICT: {:?}",
        doc.diagnostics
    );
    assert!(doc.levels.iter().all(|l| l.title != "CELL"), "conflicting CELL must not be auto-included");

    // 4. Lazy catalog hint discovers unfetched file into `missing`, then revokes cleanly if stale.
    let lazy_ctx = BuildContext {
        files: BTreeMap::from([("/w/top.sp".into(), "* top\nX1 a b LAZY_AMP\n.end\n".into())]),
        catalog: BTreeMap::from([
            ("/remote/amp.sp".into(), vec!["LAZY_AMP".into()]),
            ("/remote/other.sp".into(), vec!["UNUSED".into()]),
            ("/remote/empty.sp".into(), vec![]),
        ]),
        auto_include: true,
        ..BuildContext::default()
    };
    let opened = lazy_ctx.open(&BTreeMap::new());
    let out = outline("/w/top.sp", &opened, &BuildOptions::default()).expect("outline");
    assert!(
        out.missing.iter().any(|m| m == "/remote/amp.sp"),
        "catalog should demand /remote/amp.sp: {:?}",
        out.missing
    );
    assert!(out.missing.iter().all(|m| m != "/remote/other.sp" && m != "/remote/empty.sp"));

    // Stale catalog check: provider serves `/remote/amp.sp` WITHOUT `LAZY_AMP` (defining `STRAY` instead).
    // When using a stale `LibraryIndex` directly (catalog without re-indexing text), `library::resolve`
    // must revoke the stale auto-included file so `STRAY` does not leak into the document.
    let mut stale_index = LibraryIndex::default();
    stale_index.set_catalog(BTreeMap::from([("/remote/amp.sp".into(), vec!["LAZY_AMP".into()])]));
    let stale_files = MemoryProvider::new()
        .with("/w/top.sp", "* top\nX1 a b LAZY_AMP\n.end\n")
        .with("/remote/amp.sp", ".subckt STRAY p n\nR1 p n 1k\n.ends\n");
    let lp = LibraryProvider { files: &stale_files, index: &stale_index, enabled: true };
    let doc = build("/w/top.sp", &lp, &BuildOptions::default()).expect("build");
    assert!(doc.levels.iter().all(|l| l.title != "STRAY"), "stale catalog file leaked STRAY subckt");
    assert!(
        doc.diagnostics.iter().any(|d| d.code == codes::VIEW_AUTOINCLUDE_UNRESOLVED.number()),
        "expected VIEW_AUTOINCLUDE_UNRESOLVED: {:?}",
        doc.diagnostics
    );
}

#[test]
fn an_unlisted_definition_respects_namespace_path_and_cached_permissions() {
    struct Permission(bool);
    impl Provider for Permission {
        fn read(&self, _: &str) -> Option<String> {
            None
        }
        fn allows_reference(&self, from: &str, to: &str) -> bool {
            self.0 || from != "/<pool>/C.sp" || to != "/<pool>/first/a.sp"
        }
    }
    let ctx = BuildContext {
        auto_include: true,
        library_prefix: "/<pool>".into(),
        files: BTreeMap::from([
            ("/top.sp".into(), "* top\nX1 p n A\nX2 p n C\n.end\n".into()),
            ("/<pool>/real.sp".into(), ".subckt A p n\n.ends\n".into()),
            ("/<pool>/C.sp".into(), ".subckt C p n\nX3 p n E\n.ends\n.subckt B p n\n.ends\n".into()),
            ("/<pool>/pool/e.sp".into(), ".subckt E p n\n.ends\n".into()),
        ]),
        pool: vec!["/<pool>/real.sp".into(), "/<pool>/C.sp".into(), "/<pool>/pool/e.sp".into()],
        catalog: BTreeMap::from([("/<pool>/first/a.sp".into(), vec!["A".into(), "B".into(), "D".into()])]),
        file_paths: BTreeMap::from([
            ("/top.sp".into(), vec![RequestPathEntry::new("/<pool>/first")]),
            ("/<pool>/C.sp".into(), vec![RequestPathEntry::new("/<pool>/first")]),
        ]),
        ..Default::default()
    };
    // Supply the text only to the reader, after the catalog has been indexed.
    let loaded = MemoryProvider::new().with("/<pool>/first/a.sp", ".subckt D p n\n.ends\n.subckt E p n\n.ends\n");
    let mut cache = ReadingCache::new();
    for (allowed, local) in [(true, true), (true, true), (false, true), (true, false), (true, true)] {
        let mut context = ctx.clone();
        if !local {
            context.file_paths.insert("/<pool>/C.sp".into(), vec![RequestPathEntry::new("/<pool>/pool")]);
        }
        let opened = context.open(&BTreeMap::new());
        let permission = Permission(allowed);
        let files = Layered { layers: vec![&permission, &opened, &loaded] };
        let opts = BuildOptions::default();
        let fresh = build("/top.sp", &files, &opts).unwrap();
        let cached = build_file_cached("/top.sp", "top.sp", &files, &opts, &mut cache).unwrap().document;
        for doc in [&fresh, &cached] {
            assert_eq!(
                doc.files.iter().any(|f| f.path == "<pool>/first/a.sp"),
                allowed && local,
                "{:?}",
                doc.diagnostics
            );
            assert_eq!(doc.files.iter().any(|f| f.path == "<pool>/pool/e.sp"), !(allowed && local));
        }
    }
}

#[test]
fn reading_cache_invalidates_on_redirect_base_dir_paths_and_leaves_changes() {
    let mut cache = ReadingCache::new();
    let base_files = BTreeMap::from([
        ("/w/top.sp".into(), "* top\n.include \"part.sp\"\nX1 a b LEAF_A\n.end\n".into()),
        ("/w/part.sp".into(), ".subckt part_orig p n\n.ends\n".into()),
        ("/alt/part.sp".into(), ".subckt part_alt p n\n.ends\n".into()),
        ("/pool/leaf.sp".into(), ".subckt LEAF_A p n\n.ends\n".into()),
    ]);

    // 1. Cache invalidates when include redirect changes.
    let ctx1 = BuildContext { files: base_files.clone(), ..BuildContext::default() };
    let o1 = outline_cached("/w/top.sp", &ctx1.open(&BTreeMap::new()), &BuildOptions::default(), &mut cache).unwrap();
    assert!(o1.levels.iter().any(|l| l.title == "part_orig"));

    let ctx2 = BuildContext {
        files: base_files.clone(),
        include_redirects: BTreeMap::from([(
            "/w/top.sp".into(),
            BTreeMap::from([("part.sp".into(), IncludeRule::Direct(inc_to("/alt/part.sp")))]),
        )]),
        ..BuildContext::default()
    };
    let o2 = outline_cached("/w/top.sp", &ctx2.open(&BTreeMap::new()), &BuildOptions::default(), &mut cache).unwrap();
    assert!(o2.levels.iter().any(|l| l.title == "part_alt"));
    assert!(o2.levels.iter().all(|l| l.title != "part_orig"));

    // 2. Cache invalidates when `base_dir` changes.
    let ctx3 = BuildContext {
        files: base_files.clone(),
        base_dirs: BTreeMap::from([("/w/top.sp".into(), "/alt".into())]),
        ..BuildContext::default()
    };
    let o3 = outline_cached("/w/top.sp", &ctx3.open(&BTreeMap::new()), &BuildOptions::default(), &mut cache).unwrap();
    assert!(o3.levels.iter().any(|l| l.title == "part_alt"));

    // 3. Cache invalidates when `leaves` changes with Auto Include on.
    let ctx4 = BuildContext {
        files: base_files,
        pool: vec!["/pool/leaf.sp".into()],
        auto_include: true,
        ..BuildContext::default()
    };
    let opened = ctx4.open(&BTreeMap::new());
    let fr_no_leaves = build_file_cached("/w/top.sp", "top.sp", &opened, &BuildOptions::default(), &mut cache).unwrap();
    assert!(
        fr_no_leaves.document.levels.iter().any(|l| l.title == "LEAF_A")
            || fr_no_leaves.children.iter().any(|c| c.master == "LEAF_A" && c.host.is_some())
    );

    let with_leaves = BuildOptions {
        runtime: Options { leaves: vec!["LEAF_A".into()], ..Options::default() },
        ..BuildOptions::default()
    };
    let fr_with_leaves = build_file_cached("/w/top.sp", "top.sp", &opened, &with_leaves, &mut cache).unwrap();
    assert!(
        fr_with_leaves.children.iter().any(|c| c.master == "LEAF_A" && c.host.is_none()),
        "ReadingCache failed to invalidate when `leaves` changed"
    );
}

#[test]
fn provider_forwarding_chain_preserves_all_contextual_methods() {
    struct SpyProvider {
        inner: MemoryProvider,
        allow: std::cell::Cell<bool>,
        calls: RefCell<HashSet<&'static str>>,
    }
    impl Provider for SpyProvider {
        fn read(&self, path: &str) -> Option<String> {
            if path == "/other/explicit.rnl" {
                self.calls.borrow_mut().insert("explicit");
            }
            self.inner.read(path)
        }
        fn base_dir(&self, from: &str) -> Option<String> {
            self.calls.borrow_mut().insert("base_dir");
            (from == "/v/top.sp").then(|| "/real".into())
        }
        fn allows_reference(&self, _from: &str, _to: &str) -> bool {
            self.calls.borrow_mut().insert("allows_reference");
            self.allow.get()
        }
        fn relative_path(&self, from: &str, base: &str, target: &str) -> Option<String> {
            self.calls.borrow_mut().insert("relative_path");
            (from == "/v/top.sp" && base == "/real" && matches!(target, "rel.sp" | "explicit.rnl"))
                .then(|| format!("/other/{target}"))
        }
        fn redirect_include(&self, from: &str, target: &str, section: Option<&str>) -> Option<RedirectedInclude> {
            self.calls.borrow_mut().insert("redirect_include");
            if from == "/v/top.sp" && target == "old.sp" && section == Some("tt") {
                Some(RedirectedInclude { path: "/real/new.sp".into(), section: Some(Some("ss".into())) })
            } else {
                None
            }
        }
        fn include_candidates_from(&self, _from: &str, name: &str) -> Vec<String> {
            self.calls.borrow_mut().insert("include_candidates_from");
            vec![format!("/inc/{name}")]
        }
        fn redirect_package(&self, _from: &str, name: &str, _version: Option<&str>) -> Option<String> {
            self.calls.borrow_mut().insert("redirect_package");
            (name == "my-pkg").then(|| "/pkg/my_pkg.rnl".into())
        }
        fn package_candidates_from(&self, _from: &str, _name: &str) -> Vec<String> {
            self.calls.borrow_mut().insert("package_candidates_from");
            vec!["/pkg/other.rnl".into()]
        }
    }

    let spy = SpyProvider {
        allow: std::cell::Cell::new(true),
        inner: MemoryProvider::new()
            .with(
                "/v/top.sp",
                "* top\n\
                 * @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"my-pkg\", version=\"1.0\"); \
                 @USE-PACKAGE(name=\"other-pkg\", version=\"1.0\"); \
                 @USE-PACKAGE(name=\"explicit\", path=\"explicit.rnl\") }\n\
                 .lib \"old.sp\" tt\n\
                 .include \"bare.sp\"\n\
                 .include \"rel.sp\"\n\
                 X1 a b CALL\n\
                 .end\n",
            )
            .with("/lib/unit.sp", "* bound\n.subckt CELL a b\nR1 a b 1k\n.ends\n")
            .with("/other/explicit.rnl", &sym_pkg("explicit", "s3", &[("p", -1.0)], "S3"))
            .with("/real/new.sp", ".lib ss\n.subckt from_ss a b\n.ends\n.endl ss\n")
            .with("/other/rel.sp", ".subckt from_rel a b\n.ends\n")
            .with("/inc/bare.sp", ".subckt from_bare a b\n.ends\n")
            .with("/pkg/my_pkg.rnl", &sym_pkg("my-pkg", "s1", &[("p", -1.0)], "S1"))
            .with("/pkg/other.rnl", &sym_pkg("other-pkg", "s2", &[("p", -1.0)], "S2")),
        calls: RefCell::new(HashSet::new()),
    };

    let empty_pool: Vec<String> = Vec::new();
    let pooled = FilePool { files: &spy, paths: &empty_pool };
    let empty_overlay = MemoryProvider::new();
    let layered = Layered { layers: vec![&empty_overlay, &pooled] };
    let index = LibraryIndex::default();
    let lib_provider = LibraryProvider { files: &layered, index: &index, enabled: true };
    let mut cache = ReadingCache::new();

    // Exercise ReadingCache (`Noting`) + `Workspace` + `LibraryProvider` + `Layered` + `FilePool`.
    let mut opts = BuildOptions::default();
    opts.runtime.bindings.push(Binding {
        name: "CALL".into(),
        entry: "/lib/unit.sp".into(),
        definition: "CELL".into(),
        ..Default::default()
    });
    let outline = rnl_view::outline("/v/top.sp", &lib_provider, &opts).unwrap();
    // The bare include first misses in the local directory and then
    // resolves through PATH. The explicit package should never miss.
    assert_eq!(outline.missing, ["/real/bare.sp"]);
    assert!(spy.calls.borrow().contains("explicit"));
    spy.calls.borrow_mut().clear();
    let mut read = || build_file_cached("/v/top.sp", "top.sp", &lib_provider, &opts, &mut cache).unwrap().document;
    let first = read();
    assert!(first.diagnostics.iter().all(|d| d.severity != "error"), "{:?}", first.diagnostics);
    assert!(spy.calls.borrow().contains("allows_reference"));
    assert!(spy.calls.borrow().contains("explicit"));
    spy.allow.set(false);
    let denied = read();
    assert!(denied.diagnostics.iter().any(|d| d.message.contains("permission boundary")), "{:?}", denied.diagnostics);
    spy.allow.set(true);
    assert!(read().diagnostics.iter().all(|d| d.severity != "error"));
    let calls = spy.calls.borrow();
    for expected in [
        "base_dir",
        "relative_path",
        "allows_reference",
        "redirect_include",
        "include_candidates_from",
        "redirect_package",
        "package_candidates_from",
    ] {
        assert!(calls.contains(expected), "Provider method `{expected}` was lost in wrapper chain: {:?}", *calls);
    }
}

#[test]
fn include_and_package_paths_search_file_pool_scope_then_global() {
    let mut ctx = BuildContext {
        pool: vec!["/pool/part.sp".into(), "/pool/pdk.rnl".into()],
        file_paths: BTreeMap::from([("/top.sp".into(), vec![RequestPathEntry::new("/file")])]),
        scope_paths: vec![RequestPathEntry::new("/scope")],
        search_paths: vec!["/global".into()],
        package_dirs: vec!["/global".into()],
        ..Default::default()
    };
    let paths = |name: &str| ["file", "pool", "scope", "global"].map(|d| format!("/{d}/{name}"));
    for p in paths("part.sp").into_iter().chain(paths("pdk.rnl")) {
        ctx.files.insert(p, String::new());
    }
    let files = ctx.open(&BTreeMap::new());
    assert_eq!(files.include_candidates_from("/top.sp", "part.sp"), paths("part.sp"));
    assert_eq!(files.package_candidates_from("/top.sp", "pdk"), paths("pdk.rnl"));
}

#[test]
fn relative_implicit_includes_prefer_the_entry_directory() {
    use rnl_runtime::source::MemoryProvider;
    let files = MemoryProvider::new()
        .with("adc/top.sp", "* top\n.end\n")
        .with("adc/cell.sp", ".subckt relative a b\n.ends\n")
        .with("cell.sp", ".subckt other a b\n.ends\n");
    let mut sink = rnl_runtime::diag::Sink::new();
    let doc = rnl_host_spice::read_with_includes("adc/top.sp", &files, &mut sink, &["cell.sp".into()]).unwrap();
    assert!(doc.levels.iter().any(|l| l.path == "adc/cell.sp"));
    assert!(!doc.levels.iter().any(|l| l.path == "cell.sp"));
}
