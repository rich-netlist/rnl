//! Native Rust manifest engine IPC for the desktop viewer (zero WebAssembly).
//!
//! Parses, validates, detects and merges Format 1, Format 2 and Format 3 manifests directly
//! through `rnl-manifest`, returning the unified manifest representation and deterministic
//! effective rules fingerprint.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use rnl_manifest::{
    detect_manifest_format, effective_rules_fingerprint, looks_like_json_object_prefix, merge_patch_str,
    parse_manifest_str, validate_https_url, DetectedFormat, Manifest, MountId, ParseOptions, SessionOverrides,
    MAX_MANIFEST_BYTES,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ManifestParseRequest {
    pub input: String,
    #[serde(default)]
    pub origin: Option<String>,
    #[serde(default)]
    pub base: Option<String>,
    #[serde(default)]
    pub archive_id: Option<usize>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ManifestMergeRequest {
    pub layers: Vec<ManifestParseRequest>,
    #[serde(default)]
    pub mount_id: Option<String>,
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DetectedManifest {
    pub format: u64,
    pub path: String,
    pub text: String,
}

fn allow_loopback_http() -> bool {
    #[cfg(debug_assertions)]
    {
        std::env::var("RNL_VIEWER_ALLOW_LOOPBACK_HTTP").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}

fn check_manifest_size(input: &str) -> Result<(), String> {
    if input.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(format!("The manifest exceeds the maximum size of {MAX_MANIFEST_BYTES} bytes."));
    }
    Ok(())
}

pub fn parse_options(
    origin: Option<&str>,
    base: Option<&str>,
    archive_id: Option<usize>,
    loopback_http: bool,
) -> Result<ParseOptions, String> {
    let mut opts = match origin.unwrap_or("local") {
        "local" => ParseOptions::local_user(base.unwrap_or_default()),
        "agent" => ParseOptions::local_agent(base.unwrap_or_default()),
        "remote" => {
            let url = base.filter(|s| !s.is_empty()).ok_or("remote manifest requires a base URL")?;
            let validated = validate_https_url(url, loopback_http, "The manifest's base").map_err(|e| e.to_string())?;
            ParseOptions::remote(validated)
        }
        "archive" => ParseOptions { archive_id: archive_id.unwrap_or(0), ..ParseOptions::archive() },
        "embed" => ParseOptions::embed_inline(),
        "panel" => ParseOptions::panel_snapshot(),
        other => return Err(format!("unsupported manifest origin {other:?}")),
    };
    opts.allow_loopback_http = loopback_http;
    Ok(opts)
}

pub fn parse_manifest_impl(req: &ManifestParseRequest, loopback_http: bool) -> Result<Manifest, String> {
    check_manifest_size(&req.input)?;
    let opts = parse_options(req.origin.as_deref(), req.base.as_deref(), req.archive_id, loopback_http)?;
    parse_manifest_str(&req.input, &opts).map_err(|e| e.to_string())
}

pub fn merge_manifests_impl(
    layers: &[ManifestParseRequest],
    mount_id: &str,
    loopback_http: bool,
) -> Result<(Manifest, String), String> {
    let Some((first, rest)) = layers.split_first() else {
        return Err("merge_manifests requires at least one manifest layer".into());
    };
    let mut merged = parse_manifest_impl(first, loopback_http)?;
    for layer in rest {
        check_manifest_size(&layer.input)?;
        let opts = parse_options(layer.origin.as_deref(), layer.base.as_deref(), layer.archive_id, loopback_http)?;
        merged = merge_patch_str(&merged, &layer.input, &opts).map_err(|e| e.to_string())?;
    }
    let fingerprint =
        effective_rules_fingerprint(&MountId(mount_id.to_string()), &merged, &SessionOverrides::default());
    Ok((merged, fingerprint))
}

/// Inspect a local file by content (never suffix alone) and return its raw text if it is a Format 2 or Format 3 manifest.
pub fn detect_library_manifest_on_disk(path: &Path) -> Result<Option<DetectedManifest>, String> {
    let meta = match std::fs::metadata(path) {
        Ok(m) if m.is_file() => m,
        _ => return Ok(None),
    };
    if meta.len() > MAX_MANIFEST_BYTES {
        return Ok(None);
    }
    let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut prefix = [0u8; 512];
    let n = file.read(&mut prefix).map_err(|e| format!("{}: {e}", path.display()))?;
    if !looks_like_json_object_prefix(&prefix[..n]) {
        return Ok(None);
    }
    let mut bytes = Vec::with_capacity((meta.len() as usize).min(1024 * 1024));
    bytes.extend_from_slice(&prefix[..n]);
    let remaining_limit = (MAX_MANIFEST_BYTES + 1).saturating_sub(n as u64);
    file.take(remaining_limit).read_to_end(&mut bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return Ok(None);
    }
    let Ok(text) = String::from_utf8(bytes) else {
        return Ok(None);
    };
    let format = match detect_manifest_format(&text) {
        DetectedFormat::Format2 => 2,
        DetectedFormat::Format3 => 3,
        _ => return Ok(None),
    };
    Ok(Some(DetectedManifest { format, path: rnl_files::path_str(path), text }))
}

/// Parse and validate any Format 1, Format 2, or Format 3 manifest natively via `rnl-manifest`.
#[tauri::command]
pub fn parse_manifest(request: ManifestParseRequest) -> Result<Value, String> {
    let manifest = parse_manifest_impl(&request, allow_loopback_http())?;
    serde_json::to_value(&manifest).map_err(|e| e.to_string())
}

/// Deterministically merge one or more manifest layers and return `{ manifest, fingerprint }`.
#[tauri::command]
pub fn merge_manifests(request: ManifestMergeRequest) -> Result<Value, String> {
    let mount_id = request.mount_id.as_deref().unwrap_or("session");
    let (manifest, fingerprint) = merge_manifests_impl(&request.layers, mount_id, allow_loopback_http())?;
    Ok(json!({ "manifest": manifest, "fingerprint": fingerprint }))
}

/// Detect whether `path` on disk holds a Format 2 or Format 3 manifest by inspecting its JSON content.
#[tauri::command]
pub async fn detect_manifest(path: String) -> Result<Option<DetectedManifest>, String> {
    tauri::async_runtime::spawn_blocking(move || detect_library_manifest_on_disk(Path::new(&path)))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use rnl_manifest::{allows_global_env_fallback, PhysicalSource, TrustOrigin};

    #[test]
    fn parses_format3_local_manifest_with_unvisited_remote_url_without_network() {
        let input = r#"{
            "format": 3,
            "kind": "library",
            "entries": ["top.sp"],
            "leaves": ["nch"],
            "files": {
                "top.sp": { "src": "./top.sp" },
                "remote.inc": { "src": "https://example.invalid/models/remote.inc" }
            }
        }"#;
        let req = ManifestParseRequest {
            input: input.into(),
            origin: Some("local".into()),
            base: Some("/workspace/design".into()),
            archive_id: None,
        };
        let manifest = parse_manifest_impl(&req, false).expect("parses locally without network");
        assert_eq!(manifest.trust, TrustOrigin::LocalUser);
        assert_eq!(manifest.entries, vec!["top.sp"]);
        assert_eq!(manifest.leaves, vec!["nch"]);
        assert_eq!(
            manifest.files.get("top.sp").unwrap().anchored_source,
            Some(PhysicalSource::Local { path: "/workspace/design/top.sp".into() })
        );
        assert_eq!(
            manifest.files.get("remote.inc").unwrap().anchored_source,
            Some(PhysicalSource::Remote { url: "https://example.invalid/models/remote.inc".into() })
        );
    }

    #[test]
    fn remote_manifest_cannot_read_local_disk_or_use_global_path() {
        let input = r#"{
            "format": 3,
            "entries": ["top.sp"],
            "files": {
                "top.sp": { "src": "https://example.org/design/top.sp" }
            }
        }"#;
        let req = ManifestParseRequest {
            input: input.into(),
            origin: Some("remote".into()),
            base: Some("https://example.org/design/manifest.json".into()),
            archive_id: None,
        };
        let manifest = parse_manifest_impl(&req, false).expect("valid remote manifest");
        assert_eq!(manifest.trust, TrustOrigin::Remote);
        assert!(!allows_global_env_fallback(&manifest, "top.sp"));

        // Attempting to anchor a remote manifest with local-disk-only syntax or file:// fails.
        let bad = ManifestParseRequest {
            input: r#"{
                "format": 3,
                "entries": ["top.sp"],
                "files": { "top.sp": { "src": "file:///etc/passwd" } }
            }"#
            .into(),
            origin: Some("remote".into()),
            base: Some("https://example.org/design/manifest.json".into()),
            archive_id: None,
        };
        assert!(parse_manifest_impl(&bad, false).is_err());
    }

    #[test]
    fn merge_updates_effective_rules_fingerprint_for_rules_but_not_display_order() {
        let base = ManifestParseRequest {
            input: r#"{
                "format": 3,
                "entries": ["a.sp"],
                "files": {
                    "a.sp": {},
                    "b.inc": {}
                }
            }"#
            .into(),
            origin: Some("local".into()),
            base: Some("/work".into()),
            archive_id: None,
        };
        let order_patch = ManifestParseRequest {
            input: r#"{ "format": 3, "order": ["b.inc", "a.sp"] }"#.into(),
            origin: Some("local".into()),
            base: Some("/work".into()),
            archive_id: None,
        };
        let rule_patch = ManifestParseRequest {
            input: r#"{ "format": 3, "leaves": ["nmos_leaf"] }"#.into(),
            origin: Some("local".into()),
            base: Some("/work".into()),
            archive_id: None,
        };

        let (_, fp_base) = merge_manifests_impl(std::slice::from_ref(&base), "session", false).unwrap();
        let (_, fp_order) = merge_manifests_impl(&[base.clone(), order_patch], "session", false).unwrap();
        let (merged, fp_rule) = merge_manifests_impl(&[base, rule_patch], "session", false).unwrap();

        assert_eq!(fp_base, fp_order, "display order alone must not invalidate rules fingerprint");
        assert_ne!(fp_base, fp_rule, "changing leaves must change rules fingerprint");
        assert_eq!(merged.leaves, vec!["nmos_leaf"]);
    }

    #[test]
    fn detects_format2_and_format3_manifests_by_content_on_disk() {
        let dir = std::env::temp_dir().join(format!("rnl-desktop-manifest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let f3 = dir.join("design.rnl.json");
        std::fs::write(&f3, r#"{"format":3,"entries":["top.sp"],"files":{"top.sp":{}}}"#).unwrap();
        let spice = dir.join("top.sp");
        std::fs::write(&spice, "* top\nR1 a 0 1k\n.end\n").unwrap();

        let detected = detect_library_manifest_on_disk(&f3).unwrap().expect("detects format 3");
        assert_eq!(detected.format, 3);
        assert!(detect_library_manifest_on_disk(&spice).unwrap().is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remote_base_url_is_validated_and_loopback_http_requires_opt_in() {
        let input = r#"{"format":3,"entries":["top.sp"],"files":{"top.sp":{"src":"./top.sp"}}}"#;
        let plain_http = ManifestParseRequest {
            input: input.into(),
            origin: Some("remote".into()),
            base: Some("http://example.org/design/manifest.json".into()),
            archive_id: None,
        };
        assert!(parse_manifest_impl(&plain_http, false).is_err());

        let file_base = ManifestParseRequest {
            input: input.into(),
            origin: Some("remote".into()),
            base: Some("file:///etc/passwd".into()),
            archive_id: None,
        };
        assert!(parse_manifest_impl(&file_base, false).is_err());

        let loopback = ManifestParseRequest {
            input: input.into(),
            origin: Some("remote".into()),
            base: Some("http://127.0.0.1:8080/design/manifest.json".into()),
            archive_id: None,
        };
        assert!(parse_manifest_impl(&loopback, false).is_err());
        assert!(parse_manifest_impl(&loopback, true).is_ok());
    }
}
