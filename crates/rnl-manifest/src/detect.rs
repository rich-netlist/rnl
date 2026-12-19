//! Fast content-based manifest format detection across Format 1, Format 2 and Format 3.

use serde_json::Value;

use crate::schema::{FORMAT_1, FORMAT_2, FORMAT_3};

/// Result of inspecting a JSON text to decide whether it is an RNL manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetectedFormat {
    /// Format 1: `"format": 1` with array `"files"`.
    Format1,
    /// Format 2: `"format": 2` with object `"units"`.
    Format2,
    /// Format 3: `"format": 3` (any top-level fields beyond `format` are optional).
    Format3,
    /// JSON object with an unrecognized numeric `"format"` higher than 3 or otherwise unsupported.
    Unsupported(u64),
    /// Not an RNL manifest (plain netlist, invalid JSON, non-object JSON, or unrelated JSON).
    NotManifest,
}

/// Fast byte-prefix check before reading a full file: true if the first non-ASCII-whitespace byte
/// after an optional UTF-8 BOM is `{` (mirrors `rnl-viewer-files/src/library.rs`).
pub fn looks_like_json_object_prefix(head: &[u8]) -> bool {
    let head = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head);
    head.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{')
}

/// Detect whether `text` is an RNL manifest of Format 1, Format 2, or Format 3.
pub fn detect_manifest_format(text: &str) -> DetectedFormat {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if !looks_like_json_object_prefix(text.as_bytes()) {
        return DetectedFormat::NotManifest;
    }
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(text) else {
        return DetectedFormat::NotManifest;
    };
    let Some(version) = obj.get("format").and_then(Value::as_u64) else {
        return DetectedFormat::NotManifest;
    };
    match version {
        FORMAT_1 => {
            if obj.get("files").is_some_and(Value::is_array) {
                DetectedFormat::Format1
            } else {
                DetectedFormat::NotManifest
            }
        }
        FORMAT_2 => {
            if obj.get("units").is_some_and(Value::is_object) {
                DetectedFormat::Format2
            } else {
                DetectedFormat::NotManifest
            }
        }
        FORMAT_3 => DetectedFormat::Format3,
        other => DetectedFormat::Unsupported(other),
    }
}
