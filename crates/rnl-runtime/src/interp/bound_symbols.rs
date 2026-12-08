//! The symbols of the names bound to the interfaces of other files ([`crate::host::Binding::symbol`]):
//! a library read in place draws the instances of a unit it uses with that unit's symbol file.
//!
//! The symbol file is a package file, read as an inline copy of its own: by its path, not by its
//! name and version, so that it never meets a package of the same name and version that the
//! document uses (16.2). Of its symbols, the one named as the bound definition is taken, compared
//! as the definition's file compares names; else its only symbol. It is the block symbol of the
//! bound name, as `# @SET-SYMBOL` in the definition would make it (9.2.6). A symbol file that
//! cannot be read, is not a package, or has no such symbol is a warning, and the instances are
//! drawn with the default box.

use std::collections::{HashMap, HashSet};

use crate::diag::{codes, Loc};
use crate::source::{normalize, too_large, MOST_FILE_BYTES};

use super::obj::*;
use super::unit::{scan_package_decl, Binding};
use super::Interp;

impl Interp<'_> {
    /// Read the symbol file of each binding that an instance uses, once for each path, before the
    /// packages are prepared ([`Interp::run`]).
    pub(super) fn load_bound_symbols(&mut self) {
        if self.doc.interfaces.is_empty() {
            return;
        }
        // the bindings in use, each with the place of its first instance
        let mut first: HashMap<usize, Loc> = HashMap::new();
        for lv in &self.doc.levels {
            for inst in &lv.instances {
                if let Some(k) = self.doc.bound_of(inst) {
                    first.entry(k).or_insert_with(|| Loc::line(inst.file.clone(), inst.line.max(1)));
                }
            }
        }
        let mut used: Vec<usize> = first.keys().copied().collect();
        used.sort_unstable();
        let mut loaded: HashMap<String, UnitId> = HashMap::new();
        let mut refused: HashSet<String> = HashSet::new();
        for k in used {
            let interface = &self.doc.interfaces[k];
            let (Some(written), None) = (interface.binding.symbol.clone(), &interface.error) else { continue };
            let path = normalize(&written.replace('\\', "/"));
            if let Some(&u) = loaded.get(&path) {
                self.bound_symbol_units.push((k, u));
                continue;
            }
            if refused.contains(&path) {
                continue;
            }
            let why = match self.provider.read(&path) {
                None if self.provider.too_large(&path) => {
                    Some(format!("cannot be read: {}", too_large(MOST_FILE_BYTES)))
                }
                None => Some("cannot be read".to_string()),
                Some(text) if scan_package_decl(&text).is_none() => {
                    Some("has no header record with @PACKAGE, so it is not a package (2.7, 16.2)".to_string())
                }
                Some(_) => None,
            };
            if let Some(why) = why {
                let name = self.doc.interfaces[k].binding.name.clone();
                self.tell_bound_symbol(&written, &name, &why, first[&k].clone());
                refused.insert(path);
                continue;
            }
            let u = self.load_package_file(&path, None);
            loaded.insert(path, u);
            self.bound_symbol_units.push((k, u));
        }
    }

    /// Make the symbol of each symbol file read ([`Interp::load_bound_symbols`]) the block symbol
    /// of the name bound, after the block symbols the document's subcircuits give themselves.
    pub(super) fn bound_block_symbols(&mut self) {
        for (k, u) in self.bound_symbol_units.clone() {
            let interface = self.doc.interfaces[k].clone();
            let binding = &interface.binding;
            let written = binding.symbol.clone().unwrap_or_default();
            let at = self.first_bound_instance(k);
            let symbols: Vec<Binding> = self.units[u]
                .name_order
                .iter()
                .filter(|(prefix, _)| *prefix == '$')
                .filter_map(|key| self.units[u].names.get(key).cloned())
                .filter(|b| self.defines_symbol(b))
                .collect();
            let named = |n: &str| {
                if interface.case_sensitive {
                    n == binding.definition
                } else {
                    n.eq_ignore_ascii_case(&binding.definition)
                }
            };
            let chosen = symbols.iter().find(|b| named(&b.name)).or(match symbols.as_slice() {
                [only] => Some(only),
                _ => None,
            });
            let Some(b) = chosen.cloned() else {
                let why = if symbols.is_empty() {
                    "defines no symbol".to_string()
                } else {
                    let names: Vec<String> = symbols.iter().map(|b| format!("${}", b.name)).collect();
                    format!("defines {}, none named {}", and_list(&names), binding.definition)
                };
                self.tell_bound_symbol(&written, &binding.name, &why, at);
                continue;
            };
            let header = b.header.clone();
            let value = self.eval_member_at(b.owner, b.rec, b.index, b.embedded, &b.member, None, header, None, "");
            let symbol = value.ok().map(|v| self.binding_result(&b, None, v).0);
            let Some(symbol) = symbol.filter(|s| matches!(self.o(*s), ObjData::Symbol(_))) else {
                let why = format!("gives no symbol of ${}: its definition fails", b.name);
                self.tell_bound_symbol(&written, &binding.name, &why, at);
                continue;
            };
            let key = self.doc.key(&binding.name);
            let block =
                super::scene::BlockSymbol { pos: pos(&[-1, k as i64]), symbol, name: Some(format!("${}", b.name)) };
            self.block_symbols.entry(key).or_default().insert(b.key(), block);
        }
    }

    /// Whether a `$` name of a package is bound to a DEFINE-SYMBOL.
    fn defines_symbol(&self, b: &Binding) -> bool {
        b.member.segments.iter().any(|s| {
            s.call.as_ref().is_some_and(|call| self.kw(&call.kw, self.text_unit(b.owner, b.rec)) == "DEFINE-SYMBOL")
        })
    }

    /// The place of the first instance of the binding `k`.
    fn first_bound_instance(&self, k: usize) -> Loc {
        let inst = self.doc.levels.iter().flat_map(|lv| &lv.instances).find(|i| self.doc.bound_of(i) == Some(k));
        inst.map_or_else(|| Loc::line("", 1), |i| Loc::line(i.file.clone(), i.line.max(1)))
    }

    /// Tell why the instances of a binding are drawn with the default box (RNL8721).
    fn tell_bound_symbol(&mut self, written: &str, name: &str, why: &str, at: Loc) {
        self.sink.warning(
            codes::VIEW_BINDING_SYMBOL,
            format!("{written}, the symbol file of {name}, {why}; its instances are drawn with the default box"),
            Some(at),
        );
    }
}

/// `a`, `a and b`, `a, b and c`.
fn and_list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}
