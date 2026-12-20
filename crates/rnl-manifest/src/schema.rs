//! Canonical Format 3 manifest schema types and Format 1/2 compatibility metadata.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::identity::{PhysicalSource, TrustOrigin};
use crate::ordered::OrderedMap;

/// Supported manifest format version constants.
pub const FORMAT_1: u64 = 1;
pub const FORMAT_2: u64 = 2;
pub const FORMAT_3: u64 = 3;

/// Maximum JSON manifest size inspected when probing files on disk (256 MiB).
pub const MAX_MANIFEST_BYTES: u64 = 256 * 1024 * 1024;

/// Format 1 resource limits (matches `bindings/runtime-wasm/js/manifest.js` `MANIFEST_LIMITS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format1Limits {
    pub files: usize,
    pub file_bytes: u64,
    pub bytes: u64,
    pub project_files: usize,
    pub project_bytes: u64,
}

impl Default for Format1Limits {
    fn default() -> Self {
        Self {
            files: 300,
            file_bytes: 2 * 1024 * 1024,
            bytes: 20 * 1024 * 1024,
            project_files: 5000,
            project_bytes: 1024 * 1024 * 1024,
        }
    }
}

/// Format 2 resource limits (matches `bindings/runtime-wasm/js/manifest.js` `LIBRARY_LIMITS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format2Limits {
    pub units: usize,
    pub bindings: usize,
    pub id_length: usize,
}

impl Default for Format2Limits {
    fn default() -> Self {
        Self { units: 10_000, bindings: 100_000, id_length: 256 }
    }
}

/// Format 3 structural validation limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format3Limits {
    pub files: usize,
    pub redirects: usize,
    pub id_length: usize,
}

impl Default for Format3Limits {
    fn default() -> Self {
        Self { files: 50_000, redirects: 200_000, id_length: 64 }
    }
}

/// How a Format 3 manifest mounts into a Viewer workspace by default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ManifestKind {
    /// Mounted as an isolated library scope (own `paths`, `redirects`, `leaves`, `config`).
    Library,
    /// Merged directly into the session layer (one-shot `config` prompt, then discarded).
    #[default]
    Session,
}

/// Plain string or localized language map (`{ "en": "...", "zh": "..." }`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LocalizedText {
    Plain(String),
    Map(OrderedMap<String>),
}

/// Metadata block (`meta`) compatible with Format 1 `manifest-bar`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<LocalizedText>,
    /// Preserves Format 1 polymorphic author (`string`, `object`, or `array`), with HTTPS-filtered links.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author: Option<Value>,
    /// Source object with `url` filtered to `https://` only (`webLink`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<OrderedMap<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
}

/// Lookup category that a directory in `paths` serves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum PathUsage {
    #[serde(rename = "include")]
    Include,
    #[serde(rename = "package")]
    Package,
    #[serde(rename = "autoInclude")]
    AutoInclude,
}

impl PathUsage {
    pub const ALL: [PathUsage; 3] = [PathUsage::Include, PathUsage::Package, PathUsage::AutoInclude];
}

/// One search path entry in top-level or per-file `paths`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PathEntry {
    /// Logical directory prefix or manifest-relative path as written.
    pub path: String,
    /// Anchored physical/logical path resolved against the originating manifest's base.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchored: Option<String>,
    /// Whether subdirectories are searched recursively.
    #[serde(default)]
    pub subfolders: bool,
    /// Which lookup kinds this path participates in (defaults to all three).
    #[serde(rename = "for")]
    pub for_usages: Vec<PathUsage>,
    /// Immutable trust origin of the manifest that contributed this path.
    pub trust: TrustOrigin,
}

impl PathEntry {
    pub fn supports(&self, usage: PathUsage) -> bool {
        self.for_usages.contains(&usage)
    }

    /// Key used to deduplicate search paths during merge.
    pub fn dedup_key(&self) -> (&str, bool, &[PathUsage]) {
        let key_path = self.anchored.as_deref().unwrap_or(&self.path);
        (key_path, self.subfolders, &self.for_usages)
    }
}

/// Target of a single `include` redirect (with optional section override).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct IncludeRedirectTarget {
    /// Destination logical path in the current scope.
    pub to: String,
    /// Section replacement:
    /// - `None`: preserve the section written by the netlist (if any)
    /// - `Some(None)`: drop the section (`"section": null`)
    /// - `Some(Some(sec))`: rewrite the section to `sec`
    #[serde(default, deserialize_with = "present_section", skip_serializing_if = "Option::is_none")]
    pub section: Option<Option<String>>,
}

// Serde calls this only for a present key. A missing key uses the outer Option's default.
fn present_section<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(de).map(Some)
}

#[test]
fn include_section_preserves_drops_or_replaces() {
    for (input, expected) in [
        (serde_json::json!({"to":"lib.sp"}), None),
        (serde_json::json!({"to":"lib.sp","section":null}), Some(None)),
        (serde_json::json!({"to":"lib.sp","section":"tt"}), Some(Some("tt".to_owned()))),
    ] {
        let target: IncludeRedirectTarget = serde_json::from_value(input.clone()).unwrap();
        assert_eq!(target.section, expected);
        assert_eq!(serde_json::to_value(target).unwrap(), input);
    }
}

/// `redirects.include[match]` rule value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum IncludeRule {
    /// Applies to all sections (or unsectioned includes) of this match key.
    Direct(IncludeRedirectTarget),
    /// Per-section mapping (exact section key, plus optional `"*"` fallback).
    Sections { sections: OrderedMap<IncludeRedirectTarget> },
}

/// `redirects.package[name]` rule value.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum PackageRule {
    /// Matches any requested version of this package name.
    Direct { to: String },
    /// Per-version mapping (exact version string, plus optional `"*"` fallback).
    Versions { versions: OrderedMap<String> },
}

/// One target in a `redirects.subckt[master]` rule.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SubcktTarget {
    /// Destination logical path in the current scope.
    pub to: String,
    /// Explicit subcircuit definition name inside `to` (defaults to single definition or master name).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub definition: Option<String>,
    /// Optional logical path to a `.rnl` symbol package overriding `files[to].symbol`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    /// Optional human-readable label (shown in multi-version choosers and breadcrumbs).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// `redirects.subckt[master]` rule: either a single binding or an ordered multi-version candidate list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum SubcktRule {
    Single(SubcktTarget),
    /// Non-empty ordered list of candidates (first entry is the deterministic parent interface).
    Multi {
        candidates: Vec<SubcktTarget>,
    },
}

impl SubcktRule {
    pub fn primary(&self) -> &SubcktTarget {
        match self {
            Self::Single(t) => t,
            Self::Multi { candidates } => &candidates[0],
        }
    }

    pub fn targets(&self) -> &[SubcktTarget] {
        match self {
            Self::Single(t) => std::slice::from_ref(t),
            Self::Multi { candidates } => candidates.as_slice(),
        }
    }

    pub fn targets_mut(&mut self) -> &mut [SubcktTarget] {
        match self {
            Self::Single(t) => std::slice::from_mut(t),
            Self::Multi { candidates } => candidates.as_mut_slice(),
        }
    }
}

/// Redirect rules attached either at scope top-level or to a single [`FileEntry`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedirectTable {
    #[serde(default, skip_serializing_if = "OrderedMap::is_empty")]
    pub include: OrderedMap<IncludeRule>,
    #[serde(default, skip_serializing_if = "OrderedMap::is_empty")]
    pub package: OrderedMap<PackageRule>,
    #[serde(default, skip_serializing_if = "OrderedMap::is_empty")]
    pub subckt: OrderedMap<SubcktRule>,
}

impl RedirectTable {
    pub fn is_empty(&self) -> bool {
        self.include.is_empty() && self.package.is_empty() && self.subckt.is_empty()
    }

    pub fn rule_count(&self) -> usize {
        self.include.len() + self.package.len() + self.subckt.len()
    }
}

/// Unanchored physical source locator as written in JSON (`src`, `text`, `member`, or omitted default).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum FileSourceSpec {
    /// Omitted: defaults to the logical path relative to the manifest's base anchor.
    #[default]
    Default,
    /// Explicit relative path or HTTPS URL.
    Src { value: String },
    /// Inline netlist/package text (e.g. embed `postMessage` or panel snapshot).
    Text { text: String },
    /// Escaped archive member name inside a ZIP archive (with optional informational origin URL).
    Member {
        member: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        origin_url: Option<String>,
    },
}

/// One entry in `manifest.files[logicalPath]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    /// Raw source specification from JSON.
    pub source: FileSourceSpec,
    /// Anchored physical source resolved against the contributing manifest's base.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchored_source: Option<PhysicalSource>,
    /// Immutable security trust origin of the manifest that provided this file's content.
    pub trust: TrustOrigin,
    /// Base directory for relative `.include` directives when it differs from `dirname(logicalPath)`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_dir: Option<String>,
    /// Optional lowercase 64-hex SHA-256 integrity digest.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// Optional expected byte length.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// Optional forced parser dialect/format (`spice`, `spectre`, `rnl`, `text`, etc.).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// Optional subcircuit definition catalog hint (`None` = unindexed, `Some([])` = none, `Some([...])` = candidates).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub definitions: Option<Vec<String>>,
    /// Optional logical path to `.rnl` symbol package for this file when bound via `subckt`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    /// Optional display label for sidebar, entry chooser and breadcrumbs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// File-specific search paths (checked before scope-level `paths`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<PathEntry>,
    /// File-specific redirects (checked before scope-level `redirects`).
    #[serde(default, skip_serializing_if = "RedirectTable::is_empty")]
    pub redirects: RedirectTable,
    /// Original Format 2 unit ID when adapted from Format 2 (kept separate from logical path).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin_unit_id: Option<String>,
}

/// Proposed initial view in `display.view`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DisplayView {
    Fit { fit: bool },
    CenterScale { center: [f64; 2], scale: f64 },
}

/// Proposed display preferences (`config.display`), preserving unknown future keys.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DisplaySettings {
    /// Validated known settings and preserved unknown keys (for forward-compatible re-export).
    #[serde(flatten)]
    pub values: OrderedMap<Value>,
}

impl DisplaySettings {
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

/// Manifest `config` block (semantically split across initial location, build options, and display preferences).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Config {
    /// Initial file to display in the context of the entry (initial location; not prompted).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// Initial drawing level title or `"(top)"` (initial location; not prompted).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
    /// Build option: Auto Include toggle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_include: Option<bool>,
    /// Build option: implicit standard package (`rnl-std-all`) toggle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include_std: Option<bool>,
    /// Presentation preferences offered to the user for confirmation.
    #[serde(default, skip_serializing_if = "DisplaySettings::is_empty")]
    pub display: DisplaySettings,
    /// Keys from `display` that were invalid or unknown to this version (reported as notice).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub display_ignored: Vec<String>,
}

impl Config {
    pub fn has_promptable_display(&self) -> bool {
        !self.display.is_empty()
    }
}

/// One Format 2 `uses` binding retained at unit build scope (covers entry and all its `.include` files).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UnitBinding {
    pub name: String,
    pub target_unit_id: String,
    pub target_logical_path: String,
    pub definition: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
}

/// Lossless Format 2 unit context preserved by the Format 2 adapter.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnitContext {
    pub id: String,
    pub logical_path: String,
    pub dir: String,
    pub entry: String,
    pub definitions: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub uses: Vec<UnitBinding>,
}

/// Compatibility metadata recording exact legacy behavior for adapted Format 1 / Format 2 manifests.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "kebab-case")]
pub enum CompatMode {
    #[default]
    NativeFormat3,
    Format1 {
        /// Whether loaded from a project ZIP archive.
        archive: bool,
        /// Format 1 external manifest exception: session files may search this manifest's pool/files.
        external_cross_search: bool,
        /// Format 1 invariant: all listed files must be eagerly fetched/read and verified against SHA-256 + size.
        force_full_verify: bool,
        /// Whether `settings.autoInclude` should be applied as a ZIP project setting (true for ZIP, false for external).
        apply_auto_include_setting: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        raw_base: Option<String>,
    },
    Format2 {
        /// Per-unit build contexts preserving document-wide `uses` scope, original unit IDs and `definitions` contracts.
        units: OrderedMap<UnitContext>,
        /// Unit IDs in original `entries` order.
        entry_unit_ids: Vec<String>,
    },
}

/// Canonical in-memory Format 3 manifest (normalized output of Format 1, Format 2, or Format 3 parsing).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: u64,
    pub kind: ManifestKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<LocalizedText>,
    #[serde(default)]
    pub meta: Meta,
    #[serde(default)]
    pub entries: Vec<String>,
    #[serde(default)]
    pub leaves: Vec<String>,
    #[serde(default)]
    pub pool: Vec<String>,
    #[serde(default)]
    pub paths: Vec<PathEntry>,
    #[serde(default)]
    pub redirects: RedirectTable,
    #[serde(default)]
    pub files: OrderedMap<FileEntry>,
    /// Optional explicit UI display order (preserves arbitrary drag order even with numeric keys; never affects resolution).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub order: Option<Vec<String>>,
    #[serde(default)]
    pub config: Config,
    #[serde(default)]
    pub compat: CompatMode,
    /// Default trust origin of the root manifest itself.
    pub trust: TrustOrigin,
}

impl Manifest {
    /// Construct an empty session manifest for a given trust origin.
    pub fn empty_session(trust: TrustOrigin) -> Self {
        Self {
            format: FORMAT_3,
            kind: ManifestKind::Session,
            id: None,
            name: None,
            meta: Meta::default(),
            entries: Vec::new(),
            leaves: Vec::new(),
            pool: Vec::new(),
            paths: Vec::new(),
            redirects: RedirectTable::default(),
            files: OrderedMap::new(),
            order: None,
            config: Config::default(),
            compat: CompatMode::NativeFormat3,
            trust,
        }
    }

    /// Return the ordered list of logical file paths for GUI display (never affects lookup semantics).
    pub fn display_order(&self) -> Vec<&str> {
        if let Some(order) = &self.order {
            let mut out: Vec<&str> = Vec::with_capacity(self.files.len());
            let mut seen = std::collections::HashSet::with_capacity(self.files.len());
            for p in order {
                if self.files.contains_key(p) && seen.insert(p.as_str()) {
                    out.push(p.as_str());
                }
            }
            for k in self.files.keys() {
                if seen.insert(k) {
                    out.push(k);
                }
            }
            out
        } else {
            self.files.keys().collect()
        }
    }
}
