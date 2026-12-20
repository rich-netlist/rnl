use std::time::Instant;

use rnl_manifest::{
    allows_global_env_fallback, detect_manifest_format, dissolve_library, effective_base_dir, effective_paths,
    effective_rules_fingerprint, merge_patch_str, parse_manifest_str, parse_manifest_value, resolve_include_redirect,
    resolve_package_redirect, resolve_subckt_binding, web_link, CompatMode, DetectedFormat, DissolveCollisionPolicy,
    ErrorKind, Format1Limits, Format2Limits, Format3Limits, IncludeRedirectTarget, IncludeRule, LogicalFileId,
    Manifest, ManifestKind, MountId, ParseOptions, PathUsage, PhysicalSource, RuleOrigin, SessionOverrides, SubcktRule,
    SubcktTarget, TrustOrigin,
};
use serde_json::json;

fn sha_hex(ch: char) -> String {
    std::iter::repeat_n(ch, 64).collect()
}

// ---------------------------------------------------------------------------
// 1. Format detection
// ---------------------------------------------------------------------------

#[test]
fn detects_formats_1_2_3_unsupported_and_non_manifests() {
    assert_eq!(detect_manifest_format(r#"{"format": 1, "files": []}"#), DetectedFormat::Format1);
    assert_eq!(detect_manifest_format("\u{feff}  {\"format\": 2, \"units\": {}}"), DetectedFormat::Format2);
    assert_eq!(detect_manifest_format(r#"{"format": 3}"#), DetectedFormat::Format3);
    assert_eq!(detect_manifest_format(r#"{"format": 4, "files": {}}"#), DetectedFormat::Unsupported(4));
    assert_eq!(detect_manifest_format("* spice netlist\nR1 a 0 1k\n.end\n"), DetectedFormat::NotManifest);
    assert_eq!(detect_manifest_format(r#"{"format": 1, "files": {}}"#), DetectedFormat::NotManifest);
    assert_eq!(detect_manifest_format(r#"{"format": 2, "units": []}"#), DetectedFormat::NotManifest);
    assert_eq!(detect_manifest_format(r#"{"hello": "world"}"#), DetectedFormat::NotManifest);
}

// ---------------------------------------------------------------------------
// 2. Format 1 lossless compatibility
// ---------------------------------------------------------------------------

#[test]
fn format1_external_manifest_preserves_pool_uppercase_sha_hidden_packages_display_and_weblink() {
    let base = "https://raw.githubusercontent.com/someone/design/0123456789abcdef/examples/amp/";
    let pkg_url = "https://rich-netlist.github.io/rnl-packages/eda-style/1.0/eda-style.rnl";
    let doc = json!({
        "format": 1,
        "id": "amp-demo",
        "title": { "en": "Amplifier", "zh": "放大器" },
        "author": [{ "name": "Alice", "url": "javascript:alert(1)" }, { "name": "Bob", "url": "https://example.org/bob" }],
        "source": {
            "repo": "someone/design",
            "commit": "0123456789abcdef",
            "url": "http://insecure.example.org/repo"
        },
        "license": "MIT",
        "base": base,
        "entry": "top.scs",
        "file": "cells/amp.scs",
        "level": "amp",
        "files": [
            { "path": "top.scs", "sha256": sha_hex('A'), "size": 42 },
            { "path": "cells/amp.scs", "sha256": sha_hex('b'), "size": 30 },
            { "path": ".packages/eda-style/1.0/eda-style.rnl", "sha256": sha_hex('C'), "size": 55, "url": pkg_url }
        ],
        "pool": [".packages/eda-style/1.0/eda-style.rnl"],
        "formats": { "cells/amp.scs": "spectre" },
        "paths": [{ "path": "cells", "subfolders": true }],
        "settings": { "autoInclude": false },
        "display": {
            "view": { "center": [12.5, -4], "scale": 2 },
            "background": "dark",
            "colors": { "component": "#2275e2", "net": "red" },
            "flylines": true,
            "layout": "bad",
            "futureFlag": 123
        }
    });

    let opts = ParseOptions::remote("https://example.test/m.json");
    let parsed = parse_manifest_value(&doc, &opts).expect("valid format 1");

    assert_eq!(parsed.kind, ManifestKind::Library);
    assert_eq!(parsed.id.as_deref(), Some("amp-demo"));
    assert_eq!(parsed.entries, vec!["top.scs"]);
    assert_eq!(parsed.config.file.as_deref(), Some("cells/amp.scs"));
    assert_eq!(parsed.config.level.as_deref(), Some("amp"));
    assert_eq!(parsed.config.auto_include, Some(false));
    assert_eq!(parsed.pool, vec![".packages/eda-style/1.0/eda-style.rnl"]);
    assert_eq!(parsed.paths.len(), 1);
    assert!(parsed.paths[0].subfolders);

    // Uppercase SHA-256 normalized to lowercase.
    assert_eq!(parsed.files.get("top.scs").unwrap().sha256.as_deref(), Some(sha_hex('a').as_str()));
    assert_eq!(parsed.files.get("cells/amp.scs").unwrap().format.as_deref(), Some("spectre"));
    // Explicit per-file URL wins over base.
    assert_eq!(
        parsed.files.get(".packages/eda-style/1.0/eda-style.rnl").unwrap().anchored_source,
        Some(PhysicalSource::Remote { url: pkg_url.to_string() })
    );
    assert_eq!(
        parsed.files.get("cells/amp.scs").unwrap().anchored_source,
        Some(PhysicalSource::Remote { url: format!("{base}cells/amp.scs") })
    );

    // Non-https links stripped from author and source.
    assert!(parsed.meta.source.as_ref().unwrap().get("url").is_none());
    assert_eq!(web_link("https://example.org/x").as_deref(), Some("https://example.org/x"));
    assert_eq!(web_link("javascript:alert(1)"), None);

    // Display settings keep valid + unknown keys and list invalid + unknown in ignored.
    assert!(parsed.config.display.values.contains_key("futureFlag"));
    assert!(!parsed.config.display.values.contains_key("layout"));
    assert_eq!(parsed.config.display_ignored, vec!["colors.net", "layout", "futureFlag"]);

    // Compat mode records eager verification and cross-file external exception.
    assert_eq!(
        parsed.compat,
        CompatMode::Format1 {
            archive: false,
            external_cross_search: true,
            force_full_verify: true,
            apply_auto_include_setting: false,
            raw_base: Some(base.to_string()),
        }
    );
}

#[test]
fn format1_archive_preserves_escaped_members_and_offline_trust() {
    let doc = json!({
        "format": 1,
        "entry": "top.sp",
        "files": [
            { "path": "top.sp", "sha256": sha_hex('1'), "size": 20 },
            { "path": "gain%20.inc", "member": "gain%2520.inc", "sha256": sha_hex('2'), "size": 15, "url": "https://example.org/gain.inc" }
        ],
        "settings": { "autoInclude": true }
    });
    let parsed = parse_manifest_value(&doc, &ParseOptions::archive()).expect("valid archive");
    assert_eq!(parsed.kind, ManifestKind::Session);
    assert_eq!(parsed.id.as_deref(), Some("top"));
    assert_eq!(parsed.trust, TrustOrigin::OfflineArchive);
    assert_eq!(
        parsed.files.get("gain%20.inc").unwrap().anchored_source,
        Some(PhysicalSource::Archive {
            archive_id: 0,
            member: "gain%2520.inc".to_string(),
            origin_url: Some("https://example.org/gain.inc".to_string()),
        })
    );
    assert_eq!(
        parsed.compat,
        CompatMode::Format1 {
            archive: true,
            external_cross_search: false,
            force_full_verify: true,
            apply_auto_include_setting: true,
            raw_base: None,
        }
    );
}

#[test]
fn format1_enforces_limits_and_loopback_opt_in() {
    let doc = json!({
        "format": 1,
        "base": "http://localhost:8080/design/",
        "entry": "top.sp",
        "files": [{ "path": "top.sp", "sha256": sha_hex('a'), "size": 10 }]
    });
    let mut opts = ParseOptions::remote("https://example.test/m.json");
    // By default loopback HTTP is rejected (explicit dev opt-in required).
    assert_eq!(parse_manifest_value(&doc, &opts).unwrap_err().kind, ErrorKind::Url);
    opts.allow_loopback_http = true;
    assert!(parse_manifest_value(&doc, &opts).is_ok());

    // Size limit enforcement.
    opts.format1_limits = Format1Limits { file_bytes: 5, ..Format1Limits::default() };
    let err = parse_manifest_value(&doc, &opts).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Limit);
    assert_eq!(err.file.as_deref(), Some("top.sp"));
}

// ---------------------------------------------------------------------------
// 3. Format 2 lossless compatibility (C02 & C03 regression coverage)
// ---------------------------------------------------------------------------

#[test]
fn format2_leading_parent_nested_entry_arbitrary_ids_and_unit_wide_uses() {
    // Regression test directly covering Astra C02 & C03:
    // - Unit IDs "x/y" and "a" (arbitrary characters, cannot be raw path segments)
    // - Leading `..` in `dir: "../shared"` with nested `entry: "core/top.sp"`
    // - Both units share the EXACT SAME physical entry file `/work/shared/core/top.sp`
    // - `symbol` resolved relative to manifest dir `/work/lib`, NOT entry dir!
    // - `uses` applies across the whole unit (including `.include "instances.inc"`!)
    let doc = json!({
        "format": 2,
        "title": "Shared Entry Library",
        "entries": ["x/y", "a"],
        "packageDirs": ["../pdk/packages"],
        "searchPaths": ["../pdk/models"],
        "leaves": ["nch_lvt"],
        "units": {
            "x/y": {
                "dir": "../shared",
                "entry": "core/top.sp",
                "definitions": ["TOP"],
                "label": "Fast Variant",
                "uses": { "CMP": "cmp-fast" }
            },
            "a": {
                "dir": "../shared",
                "entry": "core/top.sp",
                "definitions": ["TOP"],
                "label": "Low-Power Variant",
                "uses": { "CMP": { "unit": "cmp-lp", "definition": "strongarm" } }
            },
            "cmp-fast": {
                "dir": "cells/fast",
                "entry": "cmp.sp",
                "definitions": ["strongarm"],
                "symbol": "../symbols/cmp.rnl"
            },
            "cmp-lp": {
                "dir": "cells/lp",
                "entry": "cmp.sp",
                "definitions": ["strongarm", "latch"],
                "symbol": "../symbols/cmp.rnl"
            }
        }
    });

    let opts = ParseOptions::local_user("/work/lib");
    let parsed = parse_manifest_value(&doc, &opts).expect("valid format 2");

    assert_eq!(parsed.kind, ManifestKind::Library);
    assert_eq!(parsed.entries.len(), 2);
    assert_ne!(parsed.entries[0], parsed.entries[1]);

    // Both logical paths are safe (no `..`, keep `.sp` extension).
    for ep in &parsed.entries {
        assert!(!ep.contains(".."), "logical path must not contain ..: {ep}");
        assert!(ep.ends_with(".sp"), "must preserve extension: {ep}");
        let entry = parsed.files.get(ep).unwrap();
        // Both share the exact same physical file `/work/shared/core/top.sp`.
        assert_eq!(entry.anchored_source, Some(PhysicalSource::Local { path: "/work/shared/core/top.sp".to_string() }));
        // True parent base_dir is `/work/shared/core` (NOT `/work/shared`!).
        assert_eq!(effective_base_dir(ep, entry), "/work/shared/core");
    }

    // Symbol resolved relative to manifest dir `/work/lib` -> `/work/symbols/cmp.rnl`.
    let fast_entry = parsed.files.get("cells/fast/cmp.sp").unwrap();
    let sym_logical = fast_entry.symbol.as_deref().unwrap();
    assert_eq!(
        parsed.files.get(sym_logical).unwrap().anchored_source,
        Some(PhysicalSource::Local { path: "/work/symbols/cmp.rnl".to_string() })
    );

    // `packageDirs` and `searchPaths` keep their strict separate usages.
    assert_eq!(effective_paths(&parsed, &parsed.entries[0], PathUsage::Package).len(), 1);
    assert_eq!(effective_paths(&parsed, &parsed.entries[0], PathUsage::Include).len(), 1);
    assert_eq!(effective_paths(&parsed, &parsed.entries[0], PathUsage::AutoInclude).len(), 0);

    // Unit-wide binding scope (C02): an instance inside an INCLUDED file `instances.inc` still resolves
    // through unit "x/y" vs unit "a"!
    let mount = MountId("m1".to_string());
    let overrides = SessionOverrides::new();
    let hit_xy = resolve_subckt_binding(&mount, &parsed, &overrides, Some("x/y"), "instances.inc", "cmp", false)
        .expect("unit x/y binding must apply to included files");
    assert_eq!(hit_xy.origin, RuleOrigin::Format2UnitContext);
    assert_eq!(hit_xy.primary.logical_path, "cells/fast/cmp.sp");
    assert_eq!(hit_xy.primary.definition, "strongarm");

    let hit_a = resolve_subckt_binding(&mount, &parsed, &overrides, Some("a"), "instances.inc", "CMP", true)
        .expect("unit a binding must apply to included files");
    assert_eq!(hit_a.primary.logical_path, "cells/lp/cmp.sp");
    assert_eq!(hit_a.primary.definition, "strongarm");
}

#[test]
fn format2_cycle_detection_and_10k_unit_scale() {
    let cyclic = json!({
        "format": 2,
        "entries": ["a"],
        "units": {
            "a": { "dir": "a", "entry": "a.scs", "definitions": ["a"], "uses": { "b": "b" } },
            "b": { "dir": "b", "entry": "b.scs", "definitions": ["b"], "uses": { "c": "c" } },
            "c": { "dir": "c", "entry": "c.scs", "definitions": ["c"], "uses": { "back": "a" } }
        }
    });
    let err = parse_manifest_value(&cyclic, &ParseOptions::local_user("/w")).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Cycle);
    assert!(err.message.contains("\"a\" → \"b\" → \"c\" → \"a\"."), "got: {}", err.message);

    // 10,000 units, ~100,000 bindings (must stay well within budget and never overflow stack).
    let mut units = serde_json::Map::with_capacity(10_000);
    for k in 0..10_000usize {
        let mut uses = serde_json::Map::new();
        for j in 1..=10usize {
            if k + j < 10_000 {
                uses.insert(format!("x{j}"), json!(format!("unit-{}", k + j)));
            }
        }
        units.insert(
            format!("unit-{k}"),
            json!({
                "dir": format!("units/unit-{k}"),
                "entry": "cell.scs",
                "definitions": ["cell"],
                "symbol": format!("interfaces/i{}/symbol.rnl", k % 7),
                "uses": uses
            }),
        );
    }
    let big = json!({ "format": 2, "entries": ["unit-0"], "units": units });
    let start = Instant::now();
    let parsed = parse_manifest_value(&big, &ParseOptions::local_user("/w")).expect("10k units valid");
    let elapsed = start.elapsed();
    assert!(matches!(parsed.compat, CompatMode::Format2 { ref units, .. } if units.len() == 10_000));
    assert!(elapsed.as_secs() < 5, "10k units took too long: {elapsed:?}");

    // Limit enforcement check.
    let mut opts = ParseOptions::local_user("/w");
    opts.format2_limits = Format2Limits { units: 2, ..Format2Limits::default() };
    let err = parse_manifest_value(&cyclic, &opts).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Limit);
}

// ---------------------------------------------------------------------------
// 4. Format 3 schema, redirects, multi-version subckt, and TrustOrigin matrix
// ---------------------------------------------------------------------------

#[test]
fn format3_redirects_sections_versions_and_multiversion_subckt() {
    let text = r#"{
        "format": 3,
        "kind": "library",
        "id": "toa-adc",
        "name": "TOA ADC",
        "entries": ["adc/top.sp"],
        "leaves": ["nch", "pch"],
        "paths": ["pdk"],
        "redirects": {
            "include": {
                "corners.scs": {
                    "sections": {
                        "tt": { "to": "pdk/models_v2.scs", "section": "tt_nom" },
                        "raw": { "to": "pdk/models_v2.scs", "section": null },
                        "*": "pdk/models_v2.scs"
                    }
                }
            },
            "package": {
                "pdk-sym": {
                    "versions": {
                        "1.0": "pkg/pdk_1.0.rnl",
                        "*": "pkg/pdk_latest.rnl"
                    }
                }
            }
        },
        "files": {
            "adc/top.sp": {
                "src": "https://toa.example.com/obj/top.sp",
                "paths": ["analog"],
                "redirects": {
                    "include": { "../legacy/old.sp": "analog/bias.sp" },
                    "subckt": {
                        "AMP": [
                            { "to": "analog/amp_sch.sp", "definition": "AMP", "label": "schematic", "symbol": "analog/amp.rnl" },
                            { "to": "analog/amp_pex.sp", "definition": "AMP", "label": "PEX (RC)" }
                        ]
                    }
                }
            },
            "analog/bias.sp": { "src": "https://toa.example.com/obj/bias.sp" },
            "analog/amp_sch.sp": { "src": "https://toa.example.com/obj/amp_sch.sp", "definitions": ["AMP"] },
            "analog/amp_pex.sp": { "src": "https://toa.example.com/obj/amp_pex.sp", "definitions": ["AMP"] },
            "analog/amp.rnl": { "src": "https://toa.example.com/obj/amp.rnl" },
            "pdk/models_v2.scs": { "src": "https://pdk.example.com/models_v2.scs" },
            "pkg/pdk_1.0.rnl": { "src": "https://pdk.example.com/pdk_1.0.rnl" },
            "pkg/pdk_latest.rnl": { "src": "https://pdk.example.com/pdk_latest.rnl" }
        }
    }"#;

    let manifest = parse_manifest_str(text, &ParseOptions::remote("https://toa.example.com/adc/manifest.json"))
        .expect("valid format 3");
    let mount = MountId("m-toa".to_string());
    let mut overrides = SessionOverrides::new();

    // Include redirects: file rule, exact section, null section drop, wildcard fallback.
    let inc1 =
        resolve_include_redirect(&mount, &manifest, &overrides, "adc/top.sp", "\"../legacy/old.sp\"", None).unwrap();
    assert_eq!(inc1.to, "analog/bias.sp");
    assert_eq!(inc1.origin, RuleOrigin::FileRule);

    let inc_tt =
        resolve_include_redirect(&mount, &manifest, &overrides, "adc/top.sp", "corners.scs", Some("tt")).unwrap();
    assert_eq!(inc_tt.to, "pdk/models_v2.scs");
    assert_eq!(inc_tt.section, Some(Some("tt_nom".to_string())));

    let inc_raw =
        resolve_include_redirect(&mount, &manifest, &overrides, "adc/top.sp", "corners.scs", Some("raw")).unwrap();
    assert_eq!(inc_raw.section, Some(None)); // section dropped

    let inc_ss =
        resolve_include_redirect(&mount, &manifest, &overrides, "adc/top.sp", "corners.scs", Some("ss")).unwrap();
    assert_eq!(inc_ss.section, None); // wildcard keeps original section

    // Package redirects: exact version > wildcard.
    assert_eq!(
        resolve_package_redirect(&mount, &manifest, &overrides, "adc/top.sp", "pdk-sym", Some("1.0")).unwrap().to,
        "pkg/pdk_1.0.rnl"
    );
    assert_eq!(
        resolve_package_redirect(&mount, &manifest, &overrides, "adc/top.sp", "pdk-sym", Some("2.0")).unwrap().to,
        "pkg/pdk_latest.rnl"
    );

    // Multi-version subckt: primary is first entry, all candidates returned in order.
    let sub = resolve_subckt_binding(&mount, &manifest, &overrides, None, "adc/top.sp", "amp", false).unwrap();
    assert_eq!(sub.primary.logical_path, "analog/amp_sch.sp");
    assert_eq!(sub.primary.symbol.as_deref(), Some("analog/amp.rnl"));
    assert_eq!(sub.candidates.len(), 2);
    assert_eq!(sub.candidates[1].label.as_deref(), Some("PEX (RC)"));

    // Session override ("Remember this choice") supersedes file rule without mutating manifest.
    overrides.set_subckt(
        LogicalFileId::new(mount.clone(), "adc/top.sp"),
        "AMP",
        SubcktRule::Single(SubcktTarget {
            to: "analog/amp_pex.sp".to_string(),
            definition: Some("AMP".to_string()),
            symbol: None,
            label: Some("PEX (RC)".to_string()),
        }),
    );
    let sub_ov = resolve_subckt_binding(&mount, &manifest, &overrides, None, "adc/top.sp", "AMP", true).unwrap();
    assert_eq!(sub_ov.origin, RuleOrigin::SessionOverride);
    assert_eq!(sub_ov.primary.logical_path, "analog/amp_pex.sp");

    // Remote files must NEVER fall back to host global PATH.
    assert!(!allows_global_env_fallback(&manifest, "adc/top.sp"));
}

#[test]
fn format3_rejects_multiversion_subckt_cycle_and_trust_violations() {
    // Cycle hidden in the 2nd candidate of a multi-version array MUST still be caught.
    let cyclic = json!({
        "format": 3,
        "files": {
            "a.sp": {
                "redirects": {
                    "subckt": { "B": ["b_ok.sp", "b_cycle.sp"] }
                }
            },
            "b_ok.sp": {},
            "b_cycle.sp": {
                "redirects": {
                    "subckt": { "A": "a.sp" }
                }
            }
        }
    });
    let err = parse_manifest_value(&cyclic, &ParseOptions::local_user("/work")).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Cycle);

    // Remote manifest attempting parent directory escape in `paths`.
    let remote_escape = json!({
        "format": 3,
        "paths": ["../etc"],
        "files": { "top.sp": {} }
    });
    let err =
        parse_manifest_value(&remote_escape, &ParseOptions::remote("https://toa.example.com/m.json")).unwrap_err();
    assert_eq!(err.kind, ErrorKind::TrustViolation);

    // Offline archive rejecting remote URL `src`.
    let offline_net = json!({
        "format": 3,
        "files": { "top.sp": { "src": "https://evil.example.com/top.sp" } }
    });
    let err = parse_manifest_value(&offline_net, &ParseOptions::archive()).unwrap_err();
    assert_eq!(err.kind, ErrorKind::TrustViolation);

    // Embed inline manifest allows `text` and `https://`, forbids mixing `text` + `src` and forbids relative `src`.
    let embed_ok = json!({
        "format": 3,
        "entries": ["top.sp"],
        "files": {
            "top.sp": { "text": "* top\nX1 a b OTA\n" },
            "ota.sp": { "src": "https://toa.example.com/ota.sp" }
        }
    });
    assert!(parse_manifest_value(&embed_ok, &ParseOptions::embed_inline()).is_ok());

    let embed_rel = json!({ "format": 3, "files": { "top.sp": { "src": "./local.sp" } } });
    assert_eq!(
        parse_manifest_value(&embed_rel, &ParseOptions::embed_inline()).unwrap_err().kind,
        ErrorKind::TrustViolation
    );

    let embed_both =
        json!({ "format": 3, "files": { "top.sp": { "text": "* x", "src": "https://toa.example.com/x.sp" } } });
    assert_eq!(parse_manifest_value(&embed_both, &ParseOptions::embed_inline()).unwrap_err().kind, ErrorKind::Schema);
}

// ---------------------------------------------------------------------------
// 5. Six-step deterministic merge pipeline (M02 regression coverage)
// ---------------------------------------------------------------------------

#[test]
fn merge_replaces_physical_tuple_atomically_and_preserves_unmodified_fields() {
    let m1 = r#"{
        "format": 3,
        "entries": ["adc/top.sp"],
        "paths": ["pdk"],
        "files": {
            "adc/top.sp": {
                "src": "https://toa.example.com/top.sp",
                "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "size": 100,
                "redirects": {
                    "subckt": { "OTA": "analog/ota.sp", "SAR": "digital/sar.sp" }
                }
            },
            "analog/ota.sp": {
                "src": "https://toa.example.com/ota_v12.sp",
                "sha256": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                "size": 500,
                "definitions": ["OTA"]
            },
            "digital/sar.sp": {
                "src": "https://toa.example.com/sar_v7.sp",
                "definitions": ["SAR"]
            }
        }
    }"#;
    let base = parse_manifest_str(m1, &ParseOptions::remote("https://toa.example.com/adc/manifest.json")).unwrap();

    // Local patch:
    // 1. Replaces `analog/ota.sp` `src` -> MUST wipe stale remote sha256/size/definitions and switch trust to LocalUser!
    // 2. Patches `adc/top.sp` redirects (adds local debug override without specifying `src`) -> MUST keep remote src/sha256/Remote trust and preserve SAR!
    // 3. Prepends `local_pdk` to paths without dropping `pdk`.
    let m2 = r#"{
        "format": 3,
        "paths": ["local_pdk"],
        "files": {
            "analog/ota.sp": { "src": "./ota_local.sp" },
            "debug/ota_dbg.sp": { "src": "./ota_dbg.sp" },
            "adc/top.sp": {
                "redirects": {
                    "subckt": { "OTA": "debug/ota_dbg.sp" }
                }
            }
        }
    }"#;
    let merged = merge_patch_str(&base, m2, &ParseOptions::local_user("/work/patch")).expect("merge succeeds");

    // 1. Replaced physical source cleared stale integrity & definitions.
    let ota = merged.files.get("analog/ota.sp").unwrap();
    assert_eq!(ota.anchored_source, Some(PhysicalSource::Local { path: "/work/patch/ota_local.sp".to_string() }));
    assert_eq!(ota.trust, TrustOrigin::LocalUser);
    assert_eq!(ota.sha256, None);
    assert_eq!(ota.size, None);
    assert_eq!(ota.definitions, None);

    // 2. Unchanged physical source kept remote src, sha256, TrustOrigin::Remote AND sibling SAR rule.
    let top = merged.files.get("adc/top.sp").unwrap();
    assert_eq!(top.anchored_source, Some(PhysicalSource::Remote { url: "https://toa.example.com/top.sp".to_string() }));
    assert_eq!(top.trust, TrustOrigin::Remote);
    assert_eq!(top.sha256.as_deref(), Some(sha_hex('a').as_str()));
    assert!(top.redirects.subckt.contains_key("SAR"));
    assert_eq!(top.redirects.subckt.get("OTA").unwrap().primary().to, "debug/ota_dbg.sp");

    // 3. Paths prepended with dedup.
    assert_eq!(merged.paths.len(), 2);
    assert_eq!(merged.paths[0].anchored.as_deref(), Some("/work/patch/local_pdk"));
    assert_eq!(merged.paths[1].path, "pdk");

    // 4. Empty `paths: []` explicitly clears paths.
    let cleared =
        merge_patch_str(&merged, r#"{"format": 3, "paths": []}"#, &ParseOptions::local_user("/work/patch")).unwrap();
    assert!(cleared.paths.is_empty());

    // 5. Deleting a referenced file (`digital/sar.sp`) fails atomically at validation step 5.
    let bad_del = r#"{"format": 3, "files": { "digital/sar.sp": null }}"#;
    let err = merge_patch_str(&merged, bad_del, &ParseOptions::local_user("/work/patch")).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Reference);

    // 6. Deleting both the redirect and the file succeeds cleanly.
    let good_del = r#"{
        "format": 3,
        "files": {
            "adc/top.sp": { "redirects": { "subckt": { "SAR": null } } },
            "digital/sar.sp": null
        }
    }"#;
    let pruned = merge_patch_str(&merged, good_del, &ParseOptions::local_user("/work/patch")).unwrap();
    assert!(!pruned.files.contains_key("digital/sar.sp"));
}

// ---------------------------------------------------------------------------
// 6. Transactional Dissolve, numeric display order & rules fingerprint
// ---------------------------------------------------------------------------

#[test]
fn dissolve_library_prefixes_on_collision_remaps_everything_and_preserves_trust() {
    let session = parse_manifest_str(
        r#"{ "format": 3, "entries": ["top.sp"], "files": { "top.sp": {} } }"#,
        &ParseOptions::local_user("/work/session"),
    )
    .unwrap();

    let remote_lib = parse_manifest_str(
        r#"{
            "format": 3,
            "kind": "library",
            "id": "toa-lib",
            "entries": ["top.sp"],
            "leaves": ["nch"],
            "paths": ["pdk"],
            "files": {
                "top.sp": {
                    "src": "https://toa.example.com/top.sp",
                    "redirects": { "subckt": { "AMP": "sub/amp.sp" } }
                },
                "sub/amp.sp": {
                    "src": "https://toa.example.com/amp.sp",
                    "symbol": "sub/amp.rnl"
                },
                "sub/amp.rnl": { "src": "https://toa.example.com/amp.rnl" }
            }
        }"#,
        &ParseOptions::remote("https://toa.example.com/manifest.json"),
    )
    .unwrap();

    let session_mount = MountId::session();
    let lib_mount = MountId("lib-1".to_string());
    let mut overrides = SessionOverrides::new();
    overrides.set_include(
        LogicalFileId::new(lib_mount.clone(), "top.sp"),
        "old.sp",
        IncludeRule::Direct(IncludeRedirectTarget { to: "sub/amp.sp".to_string(), section: None }),
    );

    // Fail policy aborts cleanly on `top.sp` collision.
    let conflict = dissolve_library(
        &session,
        &session_mount,
        &remote_lib,
        &lib_mount,
        &overrides,
        DissolveCollisionPolicy::Fail,
        Format3Limits::default(),
    )
    .unwrap_err();
    assert_eq!(conflict.kind, ErrorKind::Conflict);

    // PrefixOnConflict prefixes all library logical paths and remaps refs + overrides while preserving Remote trust.
    let outcome = dissolve_library(
        &session,
        &session_mount,
        &remote_lib,
        &lib_mount,
        &overrides,
        DissolveCollisionPolicy::PrefixOnConflict { prefix: "toa-lib".to_string() },
        Format3Limits::default(),
    )
    .expect("dissolve succeeds");

    assert!(outcome.session.files.contains_key("top.sp"));
    assert!(outcome.session.files.contains_key("toa-lib/top.sp"));
    assert!(outcome.session.files.contains_key("toa-lib/sub/amp.sp"));
    assert_eq!(outcome.session.files.get("toa-lib/top.sp").unwrap().trust, TrustOrigin::Remote);
    assert!(!allows_global_env_fallback(&outcome.session, "toa-lib/top.sp"));
    assert!(allows_global_env_fallback(&outcome.session, "top.sp"));

    // Internal redirects and symbols remapped to prefixed logical paths.
    assert_eq!(
        outcome.session.files.get("toa-lib/top.sp").unwrap().redirects.subckt.get("AMP").unwrap().primary().to,
        "toa-lib/sub/amp.sp"
    );
    assert_eq!(outcome.session.files.get("toa-lib/sub/amp.sp").unwrap().symbol.as_deref(), Some("toa-lib/sub/amp.rnl"));

    // Overrides migrated from `lib-1` to `session` and remapped.
    assert!(outcome.overrides.get(&LogicalFileId::new(lib_mount, "top.sp")).is_none());
    let migrated_inc = resolve_include_redirect(
        &session_mount,
        &outcome.session,
        &outcome.overrides,
        "toa-lib/top.sp",
        "old.sp",
        None,
    )
    .unwrap();
    assert_eq!(migrated_inc.to, "toa-lib/sub/amp.sp");
}

#[test]
fn display_order_supports_numeric_keys_without_changing_rules_fingerprint() {
    let mut m: Manifest = parse_manifest_str(
        r#"{
            "format": 3,
            "files": {
                "z.sp": {},
                "12": {},
                "1": {},
                "a.sp": {}
            },
            "order": ["z.sp", "12", "1", "a.sp"],
            "paths": ["p1", "p2"]
        }"#,
        &ParseOptions::local_user("/work"),
    )
    .unwrap();
    assert_eq!(m.display_order(), vec!["z.sp", "12", "1", "a.sp"]);

    let mount = MountId::session();
    let mut overrides = SessionOverrides::new();
    let fp1 = effective_rules_fingerprint(&mount, &m, &overrides);

    // Pure display reordering MUST NOT invalidate resolution cache fingerprint.
    m.order = Some(vec!["a.sp".to_string(), "1".to_string(), "12".to_string(), "z.sp".to_string()]);
    assert_eq!(m.display_order(), vec!["a.sp", "1", "12", "z.sp"]);
    assert_eq!(effective_rules_fingerprint(&mount, &m, &overrides), fp1);

    // Swapping PATH order MUST invalidate fingerprint!
    m.paths.swap(0, 1);
    let fp2 = effective_rules_fingerprint(&mount, &m, &overrides);
    assert_ne!(fp2, fp1);

    // Adding a session override MUST invalidate fingerprint!
    overrides.set_include(
        LogicalFileId::new(mount.clone(), "a.sp"),
        "x.inc",
        IncludeRule::Direct(IncludeRedirectTarget { to: "z.sp".to_string(), section: None }),
    );
    let fp3 = effective_rules_fingerprint(&mount, &m, &overrides);
    assert_ne!(fp3, fp2);
}

#[test]
fn a_patch_cannot_orphan_retained_unit_contexts() {
    let opts = ParseOptions::local_user("/root");
    let base = parse_manifest_value(
        &json!({
            "format":2,"entries":["main"],"units":{
                "main":{"dir":"a","entry":"top.sp","definitions":[],"uses":{"AMP":"amp"}},
                "amp":{"dir":"b","entry":"cell.sp","definitions":["AMP"],"symbol":"sym.rnl"},
                "extra":{"dir":"c","entry":"other.sp","definitions":[]}
            }
        }),
        &opts,
    )
    .unwrap();
    for key in ["c/other.sp", "b/cell.sp", "sym.rnl"] {
        let patch = json!({"format":3,"files":{(key):null}});
        let error = merge_patch_str(&base, &patch.to_string(), &opts).unwrap_err();
        assert!(error.to_string().contains(key), "{error}");
        assert!(base.files.contains_key(key));
    }
}

#[test]
fn unit_uses_and_all_redirect_candidates_form_one_graph() {
    let opts = ParseOptions::local_user("/root");
    let base = parse_manifest_value(
        &json!({
            "format":2,"entries":["top"],"units":{
                "top":{"dir":"a","entry":"top.sp","definitions":["A"],"uses":{"B":"cell"}},
                "cell":{"dir":"b","entry":"cell.sp","definitions":["B"]}
            }
        }),
        &opts,
    )
    .unwrap();
    let before = base.clone();
    let patch = json!({"format":3,"files":{
        "ok.sp":{},"b/cell.sp":{"redirects":{"subckt":{"A":["ok.sp","a/top.sp"]}}}
    }});
    let err = merge_patch_str(&base, &patch.to_string(), &opts).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Cycle);
    assert!(err.to_string().contains("a/top.sp") && err.to_string().contains("b/cell.sp"));
    assert_eq!(base, before);
    let valid = json!({"format":3,"files":{
        "ok.sp":{},"b/cell.sp":{"redirects":{"subckt":{"A":"ok.sp"}}}
    }});
    merge_patch_str(&base, &valid.to_string(), &opts).unwrap();
}

#[test]
fn unit_symbols_follow_replacement_and_removal_in_the_same_patch() {
    let opts = ParseOptions::local_user("/root");
    let base = parse_manifest_value(
        &json!({
            "format":2,"entries":["top"],"units":{
                "top":{"dir":"a","entry":"top.sp","definitions":[],"uses":{"AMP":"cell"}},
                "cell":{"dir":"b","entry":"cell.sp","definitions":["AMP"],"symbol":"old.rnl"}
            }
        }),
        &opts,
    )
    .unwrap();
    let check = |manifest: &Manifest, expected: Option<&str>| {
        let CompatMode::Format2 { units, .. } = &manifest.compat else { panic!("missing unit contexts") };
        assert_eq!(units.get("cell").unwrap().symbol.as_deref(), expected);
        assert_eq!(units.get("top").unwrap().uses[0].symbol.as_deref(), expected);
        let binding = resolve_subckt_binding(
            &MountId::session(),
            manifest,
            &SessionOverrides::new(),
            Some("top"),
            "a/top.sp",
            "AMP",
            false,
        )
        .unwrap();
        assert_eq!(binding.primary.symbol.as_deref(), expected);
    };
    let patch = json!({"format":3,"files":{
        "old.rnl":null,"new.rnl":{},"b/cell.sp":{"symbol":"new.rnl"}
    }});
    let updated = merge_patch_str(&base, &patch.to_string(), &opts).unwrap();
    check(&base, Some("old.rnl"));
    check(&updated, Some("new.rnl"));
    assert!(!updated.files.contains_key("old.rnl"));
    let clear = json!({"format":3,"files":{"new.rnl":null,"b/cell.sp":{"symbol":null}}});
    let cleared = merge_patch_str(&updated, &clear.to_string(), &opts).unwrap();
    check(&cleared, None);
    assert!(!cleared.files.contains_key("new.rnl"));
}
