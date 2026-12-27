//! `rnl comments`: the comment records of each level (2.10), as threads, in lines or as JSON.

use std::collections::{BTreeMap, HashSet};

use rnl_runtime::diag::{codes, Code};
use rnl_view::{Comment, Document};

/// The levels whose comments are listed: the one titled `level`, or every level that has a
/// comment. A title that no level has is an error that lists the titles.
fn levels<'a>(doc: &'a Document, level: Option<&str>) -> Result<Vec<&'a rnl_view::Level>, (Code, String)> {
    match level {
        Some(t) => {
            let found: Vec<_> = doc.levels.iter().filter(|l| l.title == t).collect();
            if found.is_empty() {
                let mut titles: Vec<&str> = doc.levels.iter().map(|l| l.title.as_str()).collect();
                titles.sort();
                titles.dedup();
                let text = format!("no level is titled {t}; the levels are {}", titles.join(", "));
                return Err((codes::CLI_EXPLAIN_LEVEL_NOT_FOUND, text));
            }
            Ok(found)
        }
        None => Ok(doc.levels.iter().filter(|l| !l.comments.is_empty()).collect()),
    }
}

/// The comments of the levels as JSON: for each level, its title and its comments as the Document
/// gives them ([`rnl_view::Comment`]), in the order of time.
pub fn json(doc: &Document, level: Option<&str>) -> Result<serde_json::Value, (Code, String)> {
    let levels = levels(doc, level)?;
    let list = levels.iter().map(|l| serde_json::json!({ "level": l.title, "comments": l.comments })).collect();
    Ok(serde_json::Value::Array(list))
}

/// The comments of the levels as lines: for each level a line with its title and counts, then
/// each thread, a comment and the replies to it, indented under it, each with its id, status,
/// anchor, author, time, place and marks, and its words below.
pub fn lines(doc: &Document, level: Option<&str>) -> Result<Vec<String>, (Code, String)> {
    let mut out = Vec::new();
    for l in levels(doc, level)? {
        let (ids, replies) = index(&l.comments);
        let heads = thread_heads(&l.comments, &ids, &replies);
        let open_threads = heads.iter().filter(|&&k| !l.comments[k].resolved).count();
        let count = |n: usize, noun: &str| if n == 1 { format!("1 {noun}") } else { format!("{n} {noun}s") };
        out.push(format!(
            "{} · {} ({open_threads} open), {}",
            l.title,
            count(heads.len(), "thread"),
            count(l.comments.len(), "comment")
        ));
        thread(&l.comments, &ids, &replies, &heads, &mut out);
    }
    Ok(out)
}

fn index(comments: &[Comment]) -> (HashSet<&str>, BTreeMap<&str, Vec<usize>>) {
    let ids: HashSet<&str> = comments.iter().filter_map(|c| c.id.as_deref()).collect();
    let mut replies: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (k, c) in comments.iter().enumerate() {
        if let Some(to) = c.reply.as_deref() {
            if ids.contains(to) && c.id.as_deref() != Some(to) {
                replies.entry(to).or_default().push(k);
            }
        }
    }
    (ids, replies)
}

/// Indexes of the comments that head a thread: those that answer none, answer an id not in the
/// level, answer themselves, or start a reply cycle not reached from an earlier head.
fn thread_heads(comments: &[Comment], ids: &HashSet<&str>, replies: &BTreeMap<&str, Vec<usize>>) -> Vec<usize> {
    let mut roots = Vec::new();
    for (k, c) in comments.iter().enumerate() {
        match c.reply.as_deref() {
            Some(to) if ids.contains(to) && c.id.as_deref() != Some(to) => {}
            _ => roots.push(k),
        }
    }
    let mut seen = vec![false; comments.len()];
    let mut heads = Vec::new();
    for start in roots.into_iter().chain(0..comments.len()) {
        if seen[start] {
            continue;
        }
        heads.push(start);
        let mut stack = vec![start];
        while let Some(k) = stack.pop() {
            if std::mem::replace(&mut seen[k], true) {
                continue;
            }
            if let Some(id) = comments[k].id.as_deref() {
                for &r in replies.get(id).into_iter().flatten() {
                    stack.push(r);
                }
            }
        }
    }
    heads
}

/// The comments in threads: each head in order, followed by its replies indented beneath it.
fn thread(
    comments: &[Comment],
    ids: &HashSet<&str>,
    replies: &BTreeMap<&str, Vec<usize>>,
    heads: &[usize],
    out: &mut Vec<String>,
) {
    let mut shown = vec![false; comments.len()];
    for &start in heads {
        let mut stack = vec![(start, 0)];
        while let Some((k, depth)) = stack.pop() {
            if std::mem::replace(&mut shown[k], true) {
                continue;
            }
            let c = &comments[k];
            let indent = "  ".repeat(depth + 1);
            out.push(format!("{indent}{}", head(c, depth > 0, ids.contains(c.reply.as_deref().unwrap_or("")))));
            for line in c.text.split('\n') {
                out.push(format!("{indent}  {line}"));
            }
            if let Some(id) = c.id.as_deref() {
                for &r in replies.get(id).into_iter().flatten().rev() {
                    stack.push((r, depth + 1));
                }
            }
        }
    }
}

/// A comment's line: its id, `open` or `resolved`, what it is about and where that is, who wrote
/// it and when, its file and line, and its marks.
fn head(c: &Comment, reply: bool, answered_found: bool) -> String {
    let mut parts = vec![c.id.clone().unwrap_or_else(|| "(no id)".into())];
    parts.push(if c.resolved { "resolved" } else { "open" }.into());
    // a reply that heads a thread: to a comment the level does not have, or of a cycle of replies
    match (&c.reply, reply) {
        (Some(to), false) if !answered_found => parts.push(format!("reply to {to}, not found")),
        (Some(to), false) => parts.push(format!("reply to {to}")),
        _ => {}
    }
    match (&c.anchor, &c.target, &c.origin) {
        (None, _, _) if reply || c.reply.is_some() => {}
        (None, _, _) => parts.push("the level".into()),
        (Some(a), None, _) => parts.push(format!("{a}, not found")),
        (Some(a), Some(_), Some([x, y])) => parts.push(format!("{a} at ({x}, {y})")),
        (Some(a), Some(_), None) => parts.push(format!("{a}, without a position")),
    }
    parts.extend(c.by.clone());
    parts.extend(c.time.clone());
    parts.push(format!("{}:{}", c.file, c.line));
    match c.marks.len() {
        0 => {}
        1 => parts.push("1 mark".into()),
        n => parts.push(format!("{n} marks")),
    }
    parts.join(" · ")
}

/// Print the same compact selection as the JSON summary, without raw vertex arrays.
pub fn print_summary(rows: &[serde_json::Value]) {
    for row in rows {
        println!("{} (host {})", row["level"].as_str().unwrap_or_default(), row["host"]);
        if let Some(hash) = row["revision"]["document_sha256"].as_str() {
            println!("  revision {hash}");
        }
        for c in row["comments"].as_array().into_iter().flatten() {
            let text = |name: &str| c[name].as_str().unwrap_or_default();
            let count = |field: &str, noun: &str| {
                let n = &c[field];
                format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
            };
            println!(
                "  [{}] {} · {} · {} · {}:{} · {} · {} · length {:.3} · bounds {}",
                c["thread"],
                text("id"),
                text("status"),
                text("layer"),
                text("file"),
                c["line"],
                count("mark_count", "mark"),
                count("point_count", "point"),
                c["length"].as_f64().unwrap_or_default(),
                c["bounds"]
            );
            for name in ["scope", "by", "time", "modified", "reply", "anchor", "text"] {
                if !text(name).is_empty() {
                    println!("    {name}: {}", text(name));
                }
            }
            for kind in ["intersects", "encloses", "nearby"] {
                for m in c[kind].as_array().into_iter().flatten() {
                    println!(
                        "    {kind} {} ({}, distance {:.3}, {})",
                        m["ref"].as_str().unwrap_or_default(),
                        m["kind"].as_str().unwrap_or_default(),
                        m["distance"].as_f64().unwrap_or_default(),
                        m["evidence"].as_str().unwrap_or_default()
                    );
                }
            }
            for mark in c["marks"].as_array().into_iter().flatten() {
                println!("    {}", mark["statement"].as_str().unwrap_or_default());
            }
            for object in c["context"]["objects"].as_array().into_iter().flatten() {
                let source = &object["source"];
                let location = source["file"]
                    .as_str()
                    .map(|file| format!(" {file}:{}-{}", source["first_line"], source["last_line"]))
                    .unwrap_or_default();
                println!("    {} at {}{location}", object["ref"].as_str().unwrap_or_default(), object["at"]);
            }
            if c["truncated"] == true {
                println!("    (more candidates omitted)");
            }
        }
    }
}
