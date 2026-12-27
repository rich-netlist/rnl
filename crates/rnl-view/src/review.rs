//! Opt-in inspection of comment marks. All public coordinates are in scene units, y up.
mod bundle;
mod drawing;
mod geometry;
mod marks;
mod spatial;
pub use bundle::{summary_with, SummaryOptions};
pub use drawing::{svg, svg_with, ReviewDrawOptions};
pub(crate) use geometry::bounds;
pub use spatial::summary;

use crate::{Comment, Document, Level};
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CommentStatus {
    #[default]
    All,
    Open,
    Resolved,
}

/// Select a record and its projection onto a particular drawing level.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Filter {
    pub id: Option<String>,
    pub source: Option<String>,
    pub level: Option<String>,
    pub host: Option<usize>,
    pub layer: Option<String>,
    #[serde(default)]
    pub status: Option<CommentStatus>,
    /// Palette buckets, unlike the exact layer name above.
    #[serde(default)]
    pub hidden_layers: Vec<String>,
}

pub struct Selection<'a> {
    pub level: &'a Level,
    pub indices: Vec<usize>,
}

fn key(c: &Comment, index: usize) -> String {
    c.id.clone().unwrap_or_else(|| format!("{}:{}:{}", c.file, c.line, index + 1))
}

fn layer(name: &str) -> &str {
    if name == "default" {
        "purple"
    } else {
        name
    }
}

fn bucket(name: &str) -> &'static str {
    match name {
        "red" => "red",
        "orange" => "orange",
        "blue" => "blue",
        "green" => "green",
        _ => "purple",
    }
}

struct Threads {
    root: Vec<usize>,
    resolved: Vec<bool>,
}

impl Threads {
    /// Resolve local replies first. Only a unique ID can be followed across files.
    fn new(level: &Level) -> Self {
        let comments = &level.comments;
        fn file(c: &Comment) -> (Option<usize>, &str) {
            (c.file_index, if c.file_index.is_some() { "" } else { &c.file })
        }
        let mut local = HashMap::new();
        let mut unique = HashMap::new();
        for (i, c) in comments.iter().enumerate() {
            if let Some(id) = &c.id {
                local.insert((file(c), id), i);
                unique.entry(id).and_modify(|v| *v = None).or_insert(Some(i));
            }
        }
        let parent = |i: usize| {
            let c = &comments[i];
            let id = c.reply.as_ref()?;
            local.get(&(file(c), id)).copied().or_else(|| unique.get(id).copied().flatten())
        };
        // Walk each edge once. Like the canvas, stop immediately before revisiting a record.
        let mut root = vec![usize::MAX; comments.len()];
        let mut chain = Vec::new();
        for start in 0..comments.len() {
            chain.clear();
            let mut i = start;
            while root[i] == usize::MAX {
                root[i] = i;
                chain.push(i);
                let Some(next) = parent(i) else { break };
                i = next;
            }
            if let Some(at) = chain.iter().position(|&k| k == i) {
                let mut previous = *chain.last().unwrap();
                for &k in &chain[at..] {
                    root[k] = previous;
                    previous = k;
                }
                chain.truncate(at);
            }
            for &k in &chain {
                root[k] = root[i];
            }
        }
        let mut resolved = vec![false; comments.len()];
        for (k, c) in comments.iter().enumerate() {
            resolved[root[k]] |= c.resolved;
        }
        Self { root, resolved }
    }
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
        let resolved = match filter.status.unwrap_or_default() {
            CommentStatus::All => None,
            status => Some((Threads::new(level), status == CommentStatus::Resolved)),
        };
        let mut indices = Vec::new();
        for (k, c) in level.comments.iter().enumerate() {
            let name = c.layer.as_deref().unwrap_or("default");
            if filter.id.as_ref().is_some_and(|id| *id != key(c, k))
                || filter.layer.as_deref().is_some_and(|l| layer(l) != layer(name))
                || filter.hidden_layers.iter().any(|l| bucket(l) == bucket(name))
                || resolved.as_ref().is_some_and(|(threads, wanted)| threads.resolved[threads.root[k]] != *wanted)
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
            || (filter.id.is_none()
                && (filter.level.is_some()
                    || filter.host.is_some()
                    || filter.status.is_some()
                    || !filter.hidden_layers.is_empty()))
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
