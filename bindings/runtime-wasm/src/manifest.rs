//! Parse a base and apply zero or more ordered patches without any host I/O.
//! Each input carries its own host-selected origin. Never deserialize a caller's purported
//! canonical Manifest: doing so would allow the input to provide its own anchored sources.

use rnl_manifest::{merge_patch_str, parse_manifest_str, validate_https_url, Manifest, ManifestError, ParseOptions};
use serde::Deserialize;

use super::Response;

#[derive(Deserialize)]
struct Input {
    manifest: String,
    #[serde(default)]
    options: Options,
}

#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Options {
    origin: Origin,
    base: String,
    archive_id: usize,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "lowercase")]
enum Origin {
    #[default]
    Local,
    Agent,
    Remote,
    Archive,
    Embed,
    Panel,
}

impl Options {
    fn parse(self) -> Result<ParseOptions, ManifestError> {
        Ok(match self.origin {
            Origin::Local => ParseOptions::local_user(self.base),
            Origin::Agent => ParseOptions::local_agent(self.base),
            Origin::Remote => ParseOptions::remote(validate_https_url(&self.base, false, "manifest URL")?),
            Origin::Archive => ParseOptions { archive_id: self.archive_id, ..ParseOptions::archive() },
            Origin::Embed => ParseOptions::embed_inline(),
            Origin::Panel => ParseOptions::panel_snapshot(),
        })
    }
}

#[inline(never)]
fn read(inputs: Vec<Input>) -> Result<Box<Manifest>, ManifestError> {
    let mut current: Option<Box<Manifest>> = None;
    for input in inputs {
        if input.manifest.len() as u64 > rnl_manifest::MAX_MANIFEST_BYTES {
            return Err(ManifestError::limit("The manifest exceeds the byte limit."));
        }
        let options = input.options.parse()?;
        current = Some(match current {
            None => Box::new(parse_manifest_str(&input.manifest, &options)?),
            Some(base) => Box::new(merge_patch_str(&base, &input.manifest, &options)?),
        });
    }
    current.ok_or_else(|| ManifestError::schema("A base manifest is required."))
}

#[inline(never)]
pub(super) fn respond(mut value: serde_json::Value) -> Response {
    match serde_json::from_value(value["manifest"].take()) {
        Ok(inputs) => match read(inputs) {
            Ok(manifest) => Response::Manifest(manifest),
            Err(error) => Response::ManifestError(error),
        },
        Err(error) => Response::ManifestError(ManifestError::schema(error.to_string())),
    }
}
