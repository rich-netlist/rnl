//! Shared zero-I/O manifest engine for RNL Format 3, Format 1/2 adapters, deterministic merging,
//! trust-origin isolation and scope resolution.
//!
//! This crate performs no filesystem or network I/O and compiles identically for native hosts
//! (CLI, Desktop, Local) and `wasm32-unknown-unknown` (Web, Embed, Panel).

pub mod compat;
pub mod detect;
pub mod error;
pub mod identity;
pub mod merge;
pub mod ordered;
pub mod resolve;
pub mod schema;
pub mod validate;

pub use compat::{parse_format1_value, parse_format2_value};
pub use detect::{detect_manifest_format, looks_like_json_object_prefix, DetectedFormat};
pub use error::{ErrorKind, ManifestError};
pub use identity::{
    default_manifest_id, dirname, is_loopback_host, join_rel_path, normalize_include_key, normalize_sha256,
    resolve_url_relative, validate_https_url, validate_local_rel_path, validate_logical_path, validate_manifest_id,
    web_link, BaseAnchor, LogicalFileId, MountId, PhysicalSource, TrustOrigin,
};
pub use merge::{merge_patch_str, merge_patch_value};
pub use ordered::OrderedMap;
pub use resolve::{
    allows_global_env_fallback, dissolve_library, effective_paths, effective_rules_fingerprint,
    resolve_include_redirect, resolve_package_redirect, resolve_subckt_binding, BoundCandidate,
    DissolveCollisionPolicy, DissolveOutcome, ResolvedIncludeRedirect, ResolvedPackageRedirect, ResolvedSubcktBinding,
    RuleOrigin, SessionOverrides,
};
pub use schema::{
    CompatMode, Config, DisplaySettings, DisplayView, FileEntry, FileSourceSpec, Format1Limits, Format2Limits,
    Format3Limits, IncludeRedirectTarget, IncludeRule, LocalizedText, Manifest, ManifestKind, Meta, PackageRule,
    PathEntry, PathUsage, RedirectTable, SubcktRule, SubcktTarget, UnitBinding, UnitContext, FORMAT_1, FORMAT_2,
    FORMAT_3, MAX_MANIFEST_BYTES,
};
pub use validate::{
    anchor_file_source, effective_base_dir, parse_display_settings, parse_format3_value, parse_manifest_str,
    parse_manifest_value, validate_manifest, ParseOptions,
};
