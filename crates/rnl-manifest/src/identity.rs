//! File identities, trust origins, base anchors, and pure path/URL validation helpers.

use serde::{Deserialize, Serialize};

use crate::error::ManifestError;

/// Runtime-allocated unique identifier for a mounted library or the session scope.
///
/// Distinct from a manifest's human-readable `id`, which may repeat across mounts and never acts
/// as an internal unique or security identity.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct MountId(pub String);

impl MountId {
    pub const SESSION: &'static str = "session";

    pub fn session() -> Self {
        Self(Self::SESSION.to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Logical identity of a file within a mounted scope: `(mountId, logicalPath)`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct LogicalFileId {
    pub mount_id: MountId,
    pub path: String,
}

impl LogicalFileId {
    pub fn new(mount_id: MountId, path: impl Into<String>) -> Self {
        Self { mount_id, path: path.into() }
    }
}

/// Immutable security origin bound to every manifest entry and search path.
///
/// Trust never upgrades across manifest merges, dissolves, overrides or new-window transfers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TrustOrigin {
    /// Opened directly by a person from the local filesystem.
    LocalUser,
    /// Opened by an agent under explicit startup `--allow` / `--manifest` scopes.
    LocalAgent,
    /// Loaded from an `https://` (or explicitly permitted loopback `http://`) address.
    Remote,
    /// Loaded from an offline ZIP project archive (unextracted).
    OfflineArchive,
    /// Provided inline through the web embed `postMessage` API.
    EmbedInline,
    /// Pushed into an ephemeral sidebar panel snapshot (`?shell=panel`).
    PanelSnapshot,
    /// Bundled read-only built-in packages (`rnl-std-all`, etc.).
    Builtin,
}

impl TrustOrigin {
    /// Whether resources from this origin may resolve local disk paths.
    pub fn allows_local_disk(self) -> bool {
        matches!(self, Self::LocalUser | Self::LocalAgent)
    }

    /// Whether resources from this origin may reference remote HTTPS URLs.
    ///
    /// Offline archives and built-ins must never trigger network requests.
    pub fn allows_remote_urls(self) -> bool {
        matches!(self, Self::LocalUser | Self::LocalAgent | Self::Remote | Self::EmbedInline | Self::PanelSnapshot)
    }

    /// Whether builds of files from this origin may fall back to the host's global environment PATH.
    ///
    /// Remote manifests, offline ZIPs, embeds and panel snapshots must never probe the user's
    /// local PATH directories, even when merged into the session layer.
    pub fn allows_global_env_fallback(self) -> bool {
        matches!(self, Self::LocalUser | Self::LocalAgent | Self::Builtin)
    }

    /// Whether relative source/directory paths may start with leading `..` segments.
    pub fn allows_leading_parent_dir(self) -> bool {
        matches!(self, Self::LocalUser | Self::LocalAgent)
    }

    /// Whether inline `text` entries are permitted.
    pub fn allows_inline_text(self) -> bool {
        matches!(self, Self::EmbedInline | Self::PanelSnapshot | Self::LocalUser | Self::LocalAgent)
    }
}

/// Where a manifest was loaded from, used to anchor relative `src` and `paths` entries before merge.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum BaseAnchor {
    /// Local directory containing the manifest (normalized `/`-separated, no trailing `/`).
    LocalDir { dir: String },
    /// Remote directory URL ending in `/` (or manifest URL whose filename will be stripped).
    RemoteUrl { url: String },
    /// Inside a ZIP archive (root of archive).
    Archive,
    /// Inline JSON with no base directory (relative paths without a URL/text are rejected).
    Inline,
}

/// Anchored physical source of a file entry, separate from its logical path.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum PhysicalSource {
    Local {
        path: String,
    },
    Remote {
        url: String,
    },
    Archive {
        #[serde(default)]
        archive_id: usize,
        member: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        origin_url: Option<String>,
    },
    Inline {
        key: String,
    },
    Builtin {
        path: String,
    },
}

/// Check whether a string starts with a URI scheme or Windows drive letter (`[a-z][a-z0-9+.-]*:`).
pub fn has_scheme_or_drive(s: &str) -> bool {
    let mut bytes = s.bytes();
    let Some(first) = bytes.next() else { return false };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    for b in bytes {
        if b == b':' {
            return true;
        }
        if !(b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')) {
            return false;
        }
    }
    false
}

/// Validate a logical path inside a manifest: `/`-separated relative path, no `\`, no leading `/`,
/// no scheme/drive, no empty/`.`/`..` segments. When `allow_hidden` is false, segments beginning
/// with `.` are rejected too.
pub fn validate_logical_path(path: &str, what: &str, allow_hidden: bool) -> Result<String, ManifestError> {
    if path.is_empty() || path.contains('\\') || path.starts_with('/') || has_scheme_or_drive(path) {
        return Err(ManifestError::path(format!("{what} is not a relative path: {path:?}")).with_file(path));
    }
    for part in path.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(ManifestError::path(format!(
                "{what} must be a relative path within the manifest without empty, '.' or '..' segments: {path:?}"
            ))
            .with_file(path));
        }
        if !allow_hidden && part.starts_with('.') {
            return Err(
                ManifestError::path(format!("{what} names something hidden, {part:?}: {path:?}")).with_file(path)
            );
        }
    }
    Ok(path.to_string())
}

/// Validate a local relative path (Format 2 `libraryPath` / Format 3 local `src` and `paths`).
///
/// When `allow_leading_up` is true, leading `..` segments are allowed provided at least one
/// non-`..` segment follows; inner `..`, `.`, empty segments and hidden segments (`.foo`) are
/// always rejected.
pub fn validate_local_rel_path(path: &str, what: &str, allow_leading_up: bool) -> Result<String, ManifestError> {
    if path.is_empty() || path.contains('\\') || path.starts_with('/') || has_scheme_or_drive(path) {
        return Err(ManifestError::path(format!("{what} is not a relative path: {path:?}")).with_file(path));
    }
    let parts: Vec<&str> = path.split('/').collect();
    let ups = if allow_leading_up { parts.iter().take_while(|p| **p == "..").count() } else { 0 };
    if allow_leading_up && ups == parts.len() {
        return Err(ManifestError::path(format!("{what} names no folder below the one it goes up to: {path:?}"))
            .with_file(path));
    }
    for part in &parts[ups..] {
        if part.is_empty() || *part == "." || *part == ".." {
            let qual = if allow_leading_up { "inner " } else { "" };
            return Err(ManifestError::path(format!(
                "{what} must be a relative path without empty, '.' or {qual}'..' parts: {path:?}"
            ))
            .with_file(path));
        }
        if part.starts_with('.') {
            return Err(
                ManifestError::path(format!("{what} names something hidden, {part:?}: {path:?}")).with_file(path)
            );
        }
    }
    Ok(path.to_string())
}

/// Validate a Format 3 local `src` or `paths` entry that may optionally begin with `./`.
///
/// Strips any leading `./` prefix before delegating to [`validate_local_rel_path`].
pub fn validate_local_src_path(path: &str, what: &str, allow_leading_up: bool) -> Result<String, ManifestError> {
    let mut trimmed = path;
    while let Some(rest) = trimmed.strip_prefix("./") {
        trimmed = rest;
    }
    validate_local_rel_path(trimmed, what, allow_leading_up)
}

/// Join `rel` onto `dir` with `/`, resolving `.` and `..` while keeping leading `/` or Windows
/// drive prefixes and preserving `..` segments above the root (mirrors `units.js` `resolvePath`).
pub fn join_rel_path(dir: &str, rel: &str) -> String {
    let dir_norm = dir.replace('\\', "/");
    let lead_len = if dir_norm.len() >= 3
        && dir_norm.as_bytes()[0].is_ascii_alphabetic()
        && dir_norm.as_bytes()[1] == b':'
        && dir_norm.as_bytes()[2] == b'/'
    {
        3
    } else if dir_norm.starts_with('/') {
        1
    } else {
        0
    };
    let lead = &dir_norm[..lead_len];
    let rest_dir = &dir_norm[lead_len..];
    let mut out: Vec<&str> = Vec::new();
    for part in rest_dir.split('/').chain(rel.split('/')) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." && !out.is_empty() && out.last().copied() != Some("..") {
            out.pop();
        } else {
            out.push(part);
        }
    }
    if lead.is_empty() {
        out.join("/")
    } else {
        format!("{lead}{}", out.join("/"))
    }
}

/// Parent directory of a `/`-separated path without trailing `/`, or `""` when there is no `/`.
pub fn dirname(path: &str) -> String {
    match path.rfind('/') {
        None => String::new(),
        Some(0) => "/".to_string(),
        Some(idx) => path[..idx].to_string(),
    }
}

/// Parse and validate an `https://` URL (plus optional explicit loopback `http://` dev exception).
///
/// Rejects whitespace, control characters, userinfo (`user@host`), empty hosts and invalid ports.
pub fn validate_https_url(raw: &str, allow_loopback_http: bool, what: &str) -> Result<String, ManifestError> {
    if raw.is_empty() || raw.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return Err(ManifestError::url(format!("{what} is not a valid URL: {raw:?}")));
    }
    let (scheme, rest) = if let Some(r) = raw.strip_prefix("https://") {
        ("https", r)
    } else if let Some(r) = raw.strip_prefix("http://") {
        ("http", r)
    } else if let Some((s, r)) = raw.split_once("://") {
        let lower = s.to_ascii_lowercase();
        if lower == "https" {
            ("https", r)
        } else if lower == "http" {
            ("http", r)
        } else {
            return Err(ManifestError::url(format!("{what} is not an https address: {raw:?}")));
        }
    } else {
        return Err(ManifestError::url(format!("{what} is not an https address: {raw:?}")));
    };

    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') {
        return Err(ManifestError::url(format!("{what} has an invalid host: {raw:?}")));
    }

    let (host, port_opt) = if let Some(after_open) = authority.strip_prefix('[') {
        let close = after_open
            .find(']')
            .ok_or_else(|| ManifestError::url(format!("{what} has an invalid IPv6 host: {raw:?}")))?;
        let ipv6 = &authority[..close + 2]; // includes brackets
        let tail = &after_open[close + 1..];
        let port = if tail.is_empty() {
            None
        } else if let Some(p) = tail.strip_prefix(':') {
            Some(p)
        } else {
            return Err(ManifestError::url(format!("{what} has an invalid authority: {raw:?}")));
        };
        (ipv6, port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        if h.contains(':') {
            return Err(ManifestError::url(format!("{what} has an invalid host: {raw:?}")));
        }
        (h, Some(p))
    } else {
        (authority, None)
    };

    if host.is_empty() {
        return Err(ManifestError::url(format!("{what} has an empty host: {raw:?}")));
    }
    if let Some(p) = port_opt {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return Err(ManifestError::url(format!("{what} has an invalid port: {raw:?}")));
        }
        let port: u32 = p.parse().map_err(|_| ManifestError::url(format!("{what} has an invalid port: {raw:?}")))?;
        if port == 0 || port > 65535 {
            return Err(ManifestError::url(format!("{what} has an out-of-range port: {raw:?}")));
        }
    }

    if scheme == "http" && !(allow_loopback_http && is_loopback_host(host)) {
        return Err(ManifestError::url(format!("{what} is not an https address: {raw:?}")));
    }
    Ok(raw.to_string())
}

/// Whether `host` is a local loopback name allowed for development `http://` URLs.
pub fn is_loopback_host(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    lower == "localhost" || lower == "127.0.0.1" || lower == "[::1]" || lower.ends_with(".localhost")
}

/// Keep `url` only when it is strictly an `https://` link (mirrors `manifest.js` `webLink`).
pub fn web_link(raw: &str) -> Option<String> {
    validate_https_url(raw, false, "link").ok()
}

/// Resolve a manifest-relative path `rel` against a directory/manifest URL `base_url`.
///
/// The path is resolved strictly within the same origin; `..` cannot escape above the origin root.
pub fn resolve_url_relative(base_url: &str, rel: &str, allow_loopback_http: bool) -> Result<String, ManifestError> {
    let checked_base = validate_https_url(base_url, allow_loopback_http, "The base URL")?;
    let rel_clean = validate_logical_path(rel, "A URL-relative path", true)?;
    let scheme_end = checked_base.find("://").expect("validated URL has scheme") + 3;
    let after_scheme = &checked_base[scheme_end..];
    let path_start = after_scheme.find('/').map(|i| scheme_end + i);
    let (origin, base_path) = match path_start {
        Some(idx) => {
            let tail = &checked_base[idx..];
            let end = tail.find(['?', '#']).unwrap_or(tail.len());
            (&checked_base[..idx], &tail[..end])
        }
        None => (checked_base.as_str(), "/"),
    };
    let dir_prefix = match base_path.rfind('/') {
        Some(i) => &base_path[..=i],
        None => "/",
    };
    let mut segs: Vec<&str> = Vec::new();
    for part in dir_prefix.split('/').chain(rel_clean.split('/')) {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." {
            segs.pop();
        } else {
            segs.push(part);
        }
    }
    Ok(format!("{origin}/{}", segs.join("/")))
}

/// Validate a manifest `id` (`[A-Za-z0-9_.-]{1,64}`, neither `.` nor `..`).
pub fn validate_manifest_id(id: &str) -> Result<String, ManifestError> {
    let valid = !id.is_empty()
        && id.len() <= 64
        && id != "."
        && id != ".."
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'));
    if !valid {
        return Err(ManifestError::schema(format!(
            "The manifest's id must be 1 to 64 letters, digits, '-', '_' or '.': {id:?}"
        )));
    }
    Ok(id.to_string())
}

/// Derive a default manifest `id` from an entry filename (mirrors `manifest.js` `defaultId`).
pub fn default_manifest_id(entry: Option<&str>) -> String {
    let base = entry.unwrap_or("").rsplit('/').next().unwrap_or("");
    let stem = match base.rfind('.') {
        Some(idx) => &base[..idx],
        None => base,
    };
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in stem.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-') {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches(|c| c == '.' || c == '-');
    let clipped: String = trimmed.chars().take(64).collect();
    if clipped.is_empty() {
        "project".to_string()
    } else {
        clipped
    }
}

/// Validate and normalize a 64-character SHA-256 hex digest to lowercase.
pub fn normalize_sha256(raw: &str, file: Option<&str>) -> Result<String, ManifestError> {
    if raw.len() != 64 || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(
            ManifestError::schema(format!("invalid SHA-256 digest: {raw:?}")).with_opt_file(file.map(str::to_string))
        );
    }
    Ok(raw.to_ascii_lowercase())
}

/// Normalize a raw include match key: trim whitespace, strip surrounding quotes, replace `\` with `/`.
pub fn normalize_include_key(raw: &str) -> String {
    let s = raw.trim();
    let unquoted = if (s.starts_with('"') && s.ends_with('"') && s.len() >= 2)
        || (s.starts_with('\'') && s.ends_with('\'') && s.len() >= 2)
    {
        &s[1..s.len() - 1]
    } else {
        s
    };
    unquoted.replace('\\', "/")
}

/// Check whether `s` is a valid `#RRGGBB` hex color.
pub fn is_hex_color(s: &str) -> bool {
    let bytes = s.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(|b| b.is_ascii_hexdigit())
}
