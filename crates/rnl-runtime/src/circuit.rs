//! The circuit check of a record of the solver (chapter 17).
//!
//! A record with `type="generated"` may carry `circuit`: the check of the circuit of its level as
//! the solver read it. When the check of the level as it is read now differs, the record takes no
//! effect, with one hint. The check covers the ports of the level and its instances, with those
//! that the files it includes write outside their subcircuits; not the names of nets or of
//! terminals, parameters, or the RNL of the level. It is computed over these lines:
//!
//! - for each port of the level, in order: `port`, a space, and the number of its net;
//! - then, for each instance, in the order of their names as written here, compared by their
//!   UTF-8 bytes: `inst`, a space, its name, a space, the name in its model position or `-` when
//!   it has none, and, for each terminal in order, a space and the number of its net;
//! - nets are numbered from 1 in the order in which they first appear in these lines;
//! - a name is written as the host gives it, with `A`–`Z` written `a`–`z` where the file it is
//!   written in compares names without case.
//!
//! The value is the 64-bit FNV-1a hash of the lines in UTF-8, each ended by a line feed, as 16
//! hexadecimal digits in lower case ([`crate::numbering::fnv1a`]), with no tag.

use std::collections::HashMap;

use crate::host::{HostDocument, LevelId};
use crate::numbering::fnv1a;

/// The lines that the check of the circuit of `level` is computed over (17).
pub fn lines(doc: &HostDocument, level: LevelId) -> Vec<String> {
    let lv = &doc.levels[level];
    let mut nets: HashMap<String, usize> = HashMap::new();
    let mut number = |key: String| -> usize {
        let next = nets.len() + 1;
        *nets.entry(key).or_insert(next)
    };
    let mut out = Vec::with_capacity(lv.ports.len() + lv.instances.len());
    for port in &lv.ports {
        let n = number(doc.net_key_in(level, port, &lv.file));
        out.push(format!("port {n}"));
    }
    // the instances in the order of their names as written, then of the netlist
    let mut insts: Vec<(String, usize)> = lv
        .instances
        .iter()
        .enumerate()
        .map(|(k, inst)| (written(doc, &inst.file, inst.case_sensitive, &inst.name), k))
        .collect();
    insts.sort();
    for (name, k) in insts {
        let inst = &lv.instances[k];
        let model =
            inst.model.as_deref().map_or_else(|| "-".to_string(), |m| written(doc, &inst.file, inst.case_sensitive, m));
        let mut line = format!("inst {name} {model}");
        for node in &inst.nodes {
            let n = number(doc.net_key_in(level, node, &inst.file));
            line.push(' ');
            line.push_str(&n.to_string());
        }
        out.push(line);
    }
    out
}

/// The check of the circuit of `level` (17): the 64-bit FNV-1a hash of its [`lines`], each ended
/// by a line feed, as 16 hexadecimal digits in lower case.
pub fn check(doc: &HostDocument, level: LevelId) -> String {
    let mut text = String::new();
    for l in lines(doc, level) {
        text.push_str(&l);
        text.push('\n');
    }
    format!("{:016x}", fnv1a(text.as_bytes()))
}

/// Is a value a check, 16 hexadecimal digits?
pub fn is_check(value: &str) -> bool {
    value.len() == 16 && value.chars().all(|c| c.is_ascii_hexdigit())
}

/// A name as the check writes it: as the host gives it, with `A`–`Z` in lower case where the file
/// it is written in compares names without case (3.6).
fn written(doc: &HostDocument, file: &str, case_sensitive: bool, name: &str) -> String {
    if doc.rules(file).case_sensitive && case_sensitive {
        name.to_string()
    } else {
        name.to_ascii_lowercase()
    }
}
