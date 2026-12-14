//! Opt-in inspection of comment marks. All public coordinates are in scene units, y up.
mod drawing;
mod geometry;
mod spatial;
pub use drawing::svg;
pub(crate) use geometry::bounds;
pub use spatial::summary;

use crate::{Comment, Document, Level};
use serde::Deserialize;

/// Select a record and its projection onto a particular drawing level.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    pub id: Option<String>,
    pub source: Option<String>,
    pub level: Option<String>,
    pub host: Option<usize>,
    pub layer: Option<String>,
}

pub struct Selection<'a> {
    pub level: &'a Level,
    pub indices: Vec<usize>,
}

fn key(c: &Comment, index: usize) -> String {
    c.id.clone().unwrap_or_else(|| format!("{}:{}:{}", c.file, c.line, index + 1))
}

pub fn select<'a>(doc: &'a Document, filter: &Filter) -> Result<Vec<Selection<'a>>, String> {
    let mut selected = Vec::new();
    let mut matched_level = false;
    let mut count = 0;
    for level in &doc.levels {
        if filter.level.as_ref().is_some_and(|s| s != &level.title) || filter.host.is_some_and(|h| h != level.host) {
            continue;
        }
        matched_level = true;
        let mut indices = Vec::new();
        for (k, c) in level.comments.iter().enumerate() {
            if filter.id.as_ref().is_some_and(|id| *id != key(c, k))
                || filter.layer.as_deref().is_some_and(|l| l != c.layer.as_deref().unwrap_or("default"))
                || filter.source.as_ref().is_some_and(|s| {
                    s != &c.file && !c.file_index.and_then(|i| doc.files.get(i)).is_some_and(|file| &file.path == s)
                })
            {
                continue;
            }
            indices.push(k);
        }
        count += indices.len();
        if !indices.is_empty()
            || (filter.level.is_some() && filter.id.is_none() && filter.layer.is_none() && filter.source.is_none())
        {
            selected.push(Selection { level, indices });
        }
    }
    if let Some(id) = &filter.id {
        if count == 0 {
            return Err(format!("no comment matches {id}"));
        }
        if count > 1 {
            return Err(format!(
                "comment {id} has multiple matches; select its source file and target level or host index"
            ));
        }
    }
    if !matched_level && (filter.level.is_some() || filter.host.is_some()) {
        return Err("no matching comment level".into());
    }
    Ok(selected)
}
