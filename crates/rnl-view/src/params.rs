//! The parameters of subcircuits, as a viewer shows them: what a subcircuit's definition writes,
//! what an instance gives it, and the numbers they come to. The language evaluates no parameter
//! (`${w}` shows what is written, 13.6) and nothing drawn depends on one, so this is for showing
//! only: a number is evaluated here, and a value it cannot evaluate has none.
//!
//! The evaluator takes numbers with their scale factors (SPICE's `1meg`, `2u`; Spectre's `1M`,
//! `2u`), the operators `+ - * / ^ **`, parentheses, and the common functions. Anything else, such
//! as a string, a condition or a function the netlist defines, gives no number and no diagnostic.
//! The powers and the functions that are not exact in IEEE arithmetic are libm's, so that a number
//! is the same on every platform, WebAssembly included, to the last bit.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use rnl_runtime::diag::{codes, Code, Loc};
use rnl_runtime::host::{HostDocument, Instance, LevelId, LevelKind};
use serde::{Deserialize, Serialize};

/// The parameters to build a subcircuit with ([`crate::BuildOptions::bind`]): its name, and values
/// for some of its parameters, as text, such as `"2u"`, `"1e-06"` or `"{2*l}"`. Only the Document's
/// parameter lists change; nothing is remembered.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Bind {
    pub subckt: String,
    #[serde(default)]
    pub params: BTreeMap<String, String>,
}

/// A parameter of a subcircuit: its default, the value it has here, and the number that comes to.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct SubcktParam {
    pub name: String,
    /// The default its definition writes; none when it writes none.
    pub default: Option<String>,
    /// The value it has, as written: the one bound, the one the instance gives, or the default.
    pub value: Option<String>,
    /// That value evaluated; none when it cannot be.
    pub number: Option<f64>,
    /// Where the value comes from: "bound" ([`Bind`]), "instance", "default", or "unset" when it
    /// has none.
    pub from: &'static str,
}

/// A parameter an instance writes, and the number it comes to where the instance is.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct ParamValue {
    pub name: String,
    pub value: String,
    pub number: Option<f64>,
}

/// How deep the number of a parameter is evaluated at most: the parameters whose values refer to
/// others, one inside another, and the parentheses, signs, powers and function calls of the
/// expressions they are written in, counted together. Each level takes stack, most of all in the
/// WebAssembly module, where a chain of 10,000 parameters or 10,000 parentheses ran out of it;
/// hand-written values nest a few levels. A value deeper than this has no number, with a hint.
pub(crate) const MOST_DEPTH: usize = 64;

#[derive(Clone, Debug)]
enum Entry {
    Text(String),
    Fixed(Option<f64>),
    Unset,
}

/// Values by name, the innermost scope first.
struct Env {
    frames: Vec<Vec<(String, Entry)>>,
    sensitive: bool,
    spectre: bool,
    /// The number of each value found so far, by scope and place.
    memo: Vec<Vec<Option<Option<f64>>>>,
    /// The values being evaluated, each one needed by the one before it.
    busy: Vec<(usize, usize)>,
    cycles: BTreeSet<String>,
    /// Whether an evaluation went deeper than [`MOST_DEPTH`] since it was last cleared.
    too_deep: bool,
}

impl Env {
    fn same(&self, a: &str, b: &str) -> bool {
        if self.sensitive {
            a == b
        } else {
            a.eq_ignore_ascii_case(b)
        }
    }

    /// The value `name` has, looked for from the scope `from` outwards; a later one of a scope
    /// hides an earlier one.
    fn lookup(&mut self, from: usize, name: &str, depth: usize) -> Option<f64> {
        let (f, k) = (from..self.frames.len())
            .find_map(|f| self.frames[f].iter().rposition(|(n, _)| self.same(n, name)).map(|k| (f, k)))?;
        self.get(f, k, depth)
    }

    /// The number of the value `k` of the scope `f`, needed `depth` deep.
    fn get(&mut self, f: usize, k: usize, depth: usize) -> Option<f64> {
        if let Some(v) = self.memo[f][k] {
            return v;
        }
        if depth >= MOST_DEPTH {
            self.too_deep = true;
            return None;
        }
        if let Some(start) = self.busy.iter().position(|b| *b == (f, k)) {
            let cycle: Vec<String> = self.busy[start..].iter().map(|(f, k)| self.frames[*f][*k].0.clone()).collect();
            self.cycles.extend(cycle);
            return None;
        }
        self.busy.push((f, k));
        let v = match self.frames[f][k].1.clone() {
            Entry::Text(t) => {
                let spectre = self.spectre;
                let mut deep = false;
                let v = evaluate(&t, spectre, depth, &mut |n, d| self.lookup(f, n, d), &mut deep);
                self.too_deep |= deep;
                v
            }
            Entry::Fixed(v) => v,
            Entry::Unset => None,
        };
        self.busy.pop();
        let v = v.filter(|x| x.is_finite());
        self.memo[f][k] = Some(v);
        v
    }

    /// Give the first values of the innermost scope, a subcircuit's own parameters, the entries
    /// `own`, and take those they had. The numbers of the outer scopes stay: a value is looked
    /// for from its own scope outwards, so none of them depends on the innermost one.
    fn give(&mut self, own: Vec<Entry>) -> Vec<Entry> {
        let had = self.frames[0].iter_mut().zip(own).map(|(slot, e)| std::mem::replace(&mut slot.1, e)).collect();
        self.memo[0].fill(None);
        had
    }

    fn evaluate(&mut self, text: &str) -> Option<f64> {
        let spectre = self.spectre;
        let mut deep = false;
        let v = evaluate(text, spectre, 0, &mut |n, d| self.lookup(0, n, d), &mut deep);
        self.too_deep |= deep;
        v.filter(|x| x.is_finite())
    }
}

/// The parameters of a document's subcircuits and instances, with a [`Bind`].
pub(crate) struct Params<'d> {
    doc: &'d HostDocument,
    bound: Option<(LevelId, &'d BTreeMap<String, String>)>,
    globals: Vec<(String, String)>,
    /// The scopes of each level made so far ([`Params::env`]), with the numbers found in them:
    /// made once, they serve every instance in the level and every instance of it.
    envs: HashMap<LevelId, Env>,
}

/// A diagnostic of the parameters: its severity, its kind, its message and where it is.
pub(crate) type Note = (&'static str, Code, String, Option<Loc>);

impl<'d> Params<'d> {
    pub(crate) fn new(doc: &'d HostDocument, bind: Option<&'d Bind>) -> (Params<'d>, Vec<Note>) {
        let mut notes = Vec::new();
        // the values the files set outside subcircuits are seen everywhere
        let globals = doc
            .levels
            .iter()
            .filter(|l| l.kind == LevelKind::File)
            .flat_map(|l| l.param_statements.iter().cloned())
            .collect();
        let bound = bind.and_then(|b| {
            let Some(lv) = doc.subckt_for(&b.subckt, doc.dialect.case_sensitive) else {
                let message = format!("no subcircuit {} to bind parameters to", b.subckt);
                // The binding is a tool setting, not a source statement. Anchor the missing
                // target to the main document without inventing a declaration location.
                let loc = Some(Loc::line(&doc.main().file, doc.main().line.max(1)));
                notes.push(("warning", codes::VIEW_BIND_NO_SUBCKT, message, loc));
                return None;
            };
            let level = &doc.levels[lv];
            for name in b.params.keys() {
                if !level.params.iter().any(|(n, _)| level.same_name(n, name)) {
                    let close = level
                        .params
                        .iter()
                        .map(|(n, _)| n)
                        .find(|n| distance(&n.to_lowercase(), &name.to_lowercase()) <= 2)
                        .map(|n| format!("; did you mean {n}?"))
                        .unwrap_or_default();
                    notes.push((
                        "warning",
                        codes::VIEW_BIND_PARAM_UNKNOWN,
                        format!(
                            "bound parameter {name} is not a parameter of subcircuit {}; it is ignored{close}",
                            level.name
                        ),
                        Some(Loc::line(&level.file, level.line)),
                    ));
                }
            }
            Some((lv, &b.params))
        });
        let mut params = Params { doc, bound, globals, envs: HashMap::new() };
        // parameters whose defaults refer to each other, or nest too deep, have no number
        for (lv, level) in doc.levels.iter().enumerate().filter(|(_, l)| l.kind == LevelKind::Subckt) {
            let env = params.env(lv);
            let mut deep = Vec::new();
            for (k, (name, _)) in level.params.iter().enumerate() {
                env.too_deep = false;
                env.get(0, k, 0);
                if env.too_deep {
                    deep.push(name.clone());
                }
            }
            if !deep.is_empty() {
                notes.push((
                    "hint",
                    codes::VIEW_PARAMS_TOO_DEEP,
                    format!(
                        "the parameters {} of subcircuit {} are evaluated more than {MOST_DEPTH} deep, in the \
                         parameters they refer to and the parentheses of their expressions, a limit of this \
                         implementation, so they have no number",
                        deep.join(", "),
                        level.name
                    ),
                    Some(Loc::line(&level.file, level.line)),
                ));
            }
            if !env.cycles.is_empty() {
                let names: Vec<String> = env.cycles.iter().cloned().collect();
                notes.push((
                    "hint",
                    codes::VIEW_PARAMS_CYCLE,
                    format!(
                        "the parameters {} of subcircuit {} refer to each other, so they have no number",
                        names.join(", "),
                        level.name
                    ),
                    Some(Loc::line(&level.file, level.line)),
                ));
            }
        }
        (params, notes)
    }

    /// The scopes of the level `lv` ([`scopes`]), made the first time they are asked for.
    fn env(&mut self, lv: LevelId) -> &mut Env {
        let Params { doc, bound, globals, envs } = self;
        envs.entry(lv).or_insert_with(|| scopes(doc, *bound, globals, lv))
    }
    /// The parameters of the subcircuit `lv`, with the values bound to it, or their defaults.
    pub(crate) fn level(&mut self, lv: LevelId) -> Vec<SubcktParam> {
        let doc = self.doc;
        let level = &doc.levels[lv];
        let bound = self.bound.filter(|(b, _)| *b == lv).map(|(_, v)| v);
        let env = self.env(lv);
        level
            .params
            .iter()
            .enumerate()
            .map(|(k, (name, default))| {
                let given = bound.and_then(|v| v.iter().find(|(n, _)| level.same_name(n, name)).map(|(_, v)| v));
                let default = written(default);
                let (value, from) = match (given, &default) {
                    (Some(v), _) => (Some(v.clone()), "bound"),
                    (None, Some(d)) => (Some(d.clone()), "default"),
                    (None, None) => (None, "unset"),
                };
                SubcktParam { name: name.clone(), default, value, number: env.get(0, k, 0), from }
            })
            .collect()
    }

    /// The parameters `inst` writes, evaluated in the level `parent` it is in.
    pub(crate) fn actuals(&mut self, parent: LevelId, inst: &Instance) -> Vec<ParamValue> {
        let env = self.env(parent);
        inst.params
            .iter()
            .map(|(name, value)| ParamValue { name: name.clone(), value: value.clone(), number: env.evaluate(value) })
            .collect()
    }

    /// The parameters of the subcircuit `child` for an instance of it that writes `actuals`
    /// ([`Params::actuals`]): those the instance writes, evaluated where it is, and the defaults of
    /// the others, evaluated with them.
    pub(crate) fn effective(&mut self, actuals: &[ParamValue], child: LevelId) -> Vec<SubcktParam> {
        let doc = self.doc;
        let level = &doc.levels[child];
        let given = |name: &str| actuals.iter().find(|a| level.same_name(&a.name, name));
        let own: Vec<(String, Entry)> = level
            .params
            .iter()
            .map(|(n, d)| match given(n) {
                Some(a) => (n.clone(), Entry::Fixed(a.number)),
                None => (n.clone(), default_entry(d)),
            })
            .collect();
        // each parameter has the entry of the first of its name
        let entries = level
            .params
            .iter()
            .map(|(name, _)| {
                own.iter().find(|(n, _)| level.same_name(n, name)).map_or(Entry::Unset, |(_, e)| e.clone())
            })
            .collect();
        let subckt = level.kind == LevelKind::Subckt;
        let env = self.env(child);
        let had = if subckt { env.give(entries) } else { Vec::new() };
        let out = level
            .params
            .iter()
            .enumerate()
            .map(|(k, (name, default))| {
                let default = written(default);
                let (value, from) = match (given(name), &default) {
                    (Some(a), _) => (Some(a.value.clone()), "instance"),
                    (None, Some(d)) => (Some(d.clone()), "default"),
                    (None, None) => (None, "unset"),
                };
                SubcktParam { name: name.clone(), default, value, number: env.get(0, k, 0), from }
            })
            .collect();
        if subckt {
            env.give(had);
        }
        out
    }
}

/// The scopes of the level `lv` of `doc`: its own parameters, with the values `bound` to it or
/// their defaults, and the values it sets; those of the subcircuits it is written in; and the
/// files' values, `globals`.
fn scopes(
    doc: &HostDocument,
    bound: Option<(LevelId, &BTreeMap<String, String>)>,
    globals: &[(String, String)],
    lv: LevelId,
) -> Env {
    let level = &doc.levels[lv];
    let mut frames = Vec::new();
    let mut at = Some(lv);
    while let Some(l) = at.filter(|l| doc.levels[*l].kind == LevelKind::Subckt) {
        let here = &doc.levels[l];
        let given = |name: &str| -> Option<Entry> {
            let (b, values) = bound?;
            (b == l)
                .then(|| values.iter().find(|(n, _)| here.same_name(n, name)).map(|(_, v)| Entry::Text(v.clone())))
                .flatten()
        };
        let mut frame: Vec<(String, Entry)> = here
            .params
            .iter()
            .map(|(n, d)| {
                let e = given(n).unwrap_or_else(|| default_entry(d));
                (n.clone(), e)
            })
            .collect();
        frame.extend(here.param_statements.iter().map(|(n, v)| (n.clone(), Entry::Text(v.clone()))));
        frames.push(frame);
        at = here.parent;
    }
    frames.push(globals.iter().map(|(n, v)| (n.clone(), Entry::Text(v.clone()))).collect());
    let memo = frames.iter().map(|f| vec![None; f.len()]).collect();
    Env {
        frames,
        sensitive: level.case_sensitive,
        spectre: level.case_sensitive,
        memo,
        busy: Vec::new(),
        cycles: BTreeSet::new(),
        too_deep: false,
    }
}

fn written(default: &str) -> Option<String> {
    (!default.trim().is_empty()).then(|| default.to_string())
}

fn default_entry(default: &str) -> Entry {
    match written(default) {
        Some(d) => Entry::Text(d),
        None => Entry::Unset,
    }
}

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

/// The number `text` comes to, names looked up with `lookup`; none when it does not come to one.
/// `spectre` reads scale factors as Spectre does, by case (`M` is mega, `m` milli); otherwise as
/// SPICE does, without case (`meg` is mega, `m` milli). It is evaluated `depth` deep, and goes at
/// most [`MOST_DEPTH`] deep, its names looked up as deep as they are written; past that it has no
/// number, and `too_deep` is set.
pub(crate) fn evaluate(
    text: &str,
    spectre: bool,
    depth: usize,
    lookup: &mut dyn FnMut(&str, usize) -> Option<f64>,
    too_deep: &mut bool,
) -> Option<f64> {
    let mut t = text.trim();
    // a SPICE expression in braces or single quotes; a double-quoted text is a string
    loop {
        let inner = t
            .strip_prefix('{')
            .and_then(|s| s.strip_suffix('}'))
            .or_else(|| t.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')));
        match inner {
            Some(i) => t = i.trim(),
            None => break,
        }
    }
    let tokens = lex(t, spectre)?;
    let mut p = Parser { tokens, at: 0, lookup, depth, too_deep: false };
    let v = p.sum();
    *too_deep |= p.too_deep;
    (p.at == p.tokens.len()).then_some(v?)
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Name(String),
    Op(char),
    Pow,
}

fn lex(s: &str, spectre: bool) -> Option<Vec<Tok>> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut k = 0;
    while k < chars.len() {
        let c = chars[k];
        if c.is_whitespace() {
            k += 1;
        } else if c.is_ascii_digit() || (c == '.' && chars.get(k + 1).is_some_and(|d| d.is_ascii_digit())) {
            let start = k;
            while k < chars.len() && (chars[k].is_ascii_digit() || chars[k] == '.') {
                k += 1;
            }
            if k < chars.len() && matches!(chars[k], 'e' | 'E') {
                let mut j = k + 1;
                if j < chars.len() && matches!(chars[j], '+' | '-') {
                    j += 1;
                }
                if j < chars.len() && chars[j].is_ascii_digit() {
                    while j < chars.len() && chars[j].is_ascii_digit() {
                        j += 1;
                    }
                    k = j;
                }
            }
            let mantissa: f64 = chars[start..k].iter().collect::<String>().parse().ok()?;
            let unit_start = k;
            while k < chars.len() && (chars[k].is_ascii_alphabetic() || chars[k] == '_' || chars[k] == '%') {
                k += 1;
            }
            let unit: String = chars[unit_start..k].iter().collect();
            out.push(Tok::Num(mantissa * scale(&unit, spectre)));
        } else if c.is_alphabetic() || c == '_' {
            let start = k;
            while k < chars.len() && (chars[k].is_alphanumeric() || chars[k] == '_' || chars[k] == '.') {
                k += 1;
            }
            out.push(Tok::Name(chars[start..k].iter().collect()));
        } else if c == '*' && chars.get(k + 1) == Some(&'*') {
            out.push(Tok::Pow);
            k += 2;
        } else if c == '^' {
            out.push(Tok::Pow);
            k += 1;
        } else if "+-*/(),".contains(c) {
            out.push(Tok::Op(c));
            k += 1;
        } else {
            return None;
        }
    }
    Some(out)
}

/// The factor of a scale factor and unit after a number: `u` in `2u`, `meg` in `1meg`, `k` in
/// `10kohm`; the letters after the factor are a unit and count for nothing.
fn scale(unit: &str, spectre: bool) -> f64 {
    if spectre {
        return match unit.chars().next() {
            Some('T') => 1e12,
            Some('G') => 1e9,
            Some('M') => 1e6,
            Some('K' | 'k') => 1e3,
            Some('%' | 'c') => 1e-2,
            Some('m') => 1e-3,
            Some('u') => 1e-6,
            Some('n') => 1e-9,
            Some('p') => 1e-12,
            Some('f') => 1e-15,
            Some('a') => 1e-18,
            _ => 1.0,
        };
    }
    let low = unit.to_lowercase();
    if low.starts_with("meg") {
        return 1e6;
    }
    if low.starts_with("mil") {
        return 25.4e-6;
    }
    match low.chars().next() {
        Some('t') => 1e12,
        Some('g') => 1e9,
        Some('x') => 1e6,
        Some('k') => 1e3,
        Some('m') => 1e-3,
        Some('u') => 1e-6,
        Some('n') => 1e-9,
        Some('p') => 1e-12,
        Some('f') => 1e-15,
        Some('a') => 1e-18,
        _ => 1.0,
    }
}

struct Parser<'l> {
    tokens: Vec<Tok>,
    at: usize,
    lookup: &'l mut dyn FnMut(&str, usize) -> Option<f64>,
    /// How deep it is: every nesting of the grammar goes through [`Parser::unary`].
    depth: usize,
    too_deep: bool,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.tokens.get(self.at)
    }

    fn eat(&mut self, t: &Tok) -> bool {
        if self.peek() == Some(t) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn sum(&mut self) -> Option<f64> {
        let mut v = self.product()?;
        loop {
            if self.eat(&Tok::Op('+')) {
                v += self.product()?;
            } else if self.eat(&Tok::Op('-')) {
                v -= self.product()?;
            } else {
                return Some(v);
            }
        }
    }

    fn product(&mut self) -> Option<f64> {
        let mut v = self.unary()?;
        loop {
            if self.eat(&Tok::Op('*')) {
                v *= self.unary()?;
            } else if self.eat(&Tok::Op('/')) {
                v /= self.unary()?;
            } else {
                return Some(v);
            }
        }
    }

    fn unary(&mut self) -> Option<f64> {
        if self.depth >= MOST_DEPTH {
            self.too_deep = true;
            return None;
        }
        self.depth += 1;
        let v = self.signed();
        self.depth -= 1;
        v
    }

    fn signed(&mut self) -> Option<f64> {
        if self.eat(&Tok::Op('-')) {
            return Some(-self.unary()?);
        }
        if self.eat(&Tok::Op('+')) {
            return self.unary();
        }
        self.power()
    }

    fn power(&mut self) -> Option<f64> {
        let base = self.primary()?;
        if self.eat(&Tok::Pow) {
            // right to left: 2^3^2 is 2^9
            let exp = self.unary()?;
            return Some(libm::pow(base, exp));
        }
        Some(base)
    }

    fn primary(&mut self) -> Option<f64> {
        match self.peek()?.clone() {
            Tok::Num(v) => {
                self.at += 1;
                Some(v)
            }
            Tok::Op('(') => {
                self.at += 1;
                let v = self.sum()?;
                self.eat(&Tok::Op(')')).then_some(v)
            }
            Tok::Name(name) => {
                self.at += 1;
                if self.eat(&Tok::Op('(')) {
                    let mut args = Vec::new();
                    if !self.eat(&Tok::Op(')')) {
                        loop {
                            args.push(self.sum()?);
                            if self.eat(&Tok::Op(')')) {
                                break;
                            }
                            if !self.eat(&Tok::Op(',')) {
                                return None;
                            }
                        }
                    }
                    return function(&name.to_lowercase(), &args);
                }
                (self.lookup)(&name, self.depth)
            }
            _ => None,
        }
    }
}

fn function(name: &str, a: &[f64]) -> Option<f64> {
    let one = || (a.len() == 1).then(|| a[0]);
    let two = || (a.len() == 2).then(|| (a[0], a[1]));
    Some(match name {
        "sqrt" => one()?.sqrt(),
        "abs" => one()?.abs(),
        "exp" => libm::exp(one()?),
        "log" | "ln" => libm::log(one()?),
        "log10" => libm::log10(one()?),
        "int" | "trunc" => one()?.trunc(),
        "floor" => one()?.floor(),
        "ceil" => one()?.ceil(),
        "sin" => libm::sin(one()?),
        "cos" => libm::cos(one()?),
        "tan" => libm::tan(one()?),
        "atan" => libm::atan(one()?),
        "sinh" => libm::sinh(one()?),
        "cosh" => libm::cosh(one()?),
        "tanh" => libm::tanh(one()?),
        "pow" => {
            let (x, y) = two()?;
            libm::pow(x, y)
        }
        "pwr" => {
            let (x, y) = two()?;
            x.signum() * libm::pow(x.abs(), y)
        }
        "min" if !a.is_empty() => a.iter().copied().fold(f64::INFINITY, f64::min),
        "max" if !a.is_empty() => a.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A netlist of nested subcircuits whose parameters refer to the files' values, to those of
    /// the subcircuits they are written in, and to each other.
    const NESTED: &str = "* params
.param g=2 h='g*3'
.subckt inner a b params: w=1u l='2*w' m=l
R1 a b r='w*l'
.ends
.subckt outer a b params: k=3
.param q='k*g'
X1 a b inner w='q'
X2 a b inner l=5
X3 a b inner
X4 a b inner w='h+k' m=7
.ends
.subckt cyc a b params: p='r' r='p' s=1
R1 a b 1
.ends
X0 n1 0 outer k=4
X5 n2 0 inner
Xc n3 0 cyc
.end
";

    /// Every list of parameters of the document read from `text`: each subcircuit's, and, for
    /// each instance of one, those it writes and those of the subcircuit for it, with the scopes
    /// kept between the calls, or `fresh`, made again for each.
    fn lists(doc: &HostDocument, bind: Option<&Bind>, fresh: bool) -> Vec<String> {
        let (mut params, notes) = Params::new(doc, bind);
        let mut out = vec![format!("{notes:?}")];
        for (lv, level) in doc.levels.iter().enumerate() {
            if fresh {
                params.envs.clear();
            }
            if level.kind == LevelKind::Subckt {
                out.push(format!("{} {:?}", level.name, params.level(lv)));
            }
            for inst in level.instances.iter().filter(|i| i.is_subckt) {
                if fresh {
                    params.envs.clear();
                }
                let actuals = params.actuals(lv, inst);
                if fresh {
                    params.envs.clear();
                }
                let effective = doc.subckt_of(inst).map(|child| params.effective(&actuals, child));
                out.push(format!("{}/{} {actuals:?} {effective:?}", level.name, inst.name));
            }
        }
        out
    }

    #[test]
    fn the_scopes_kept_give_the_numbers_made_again() {
        let files = crate::MemoryProvider::new().with("/w/n.sp", NESTED);
        let doc = crate::read_host("/w/n.sp", None, &files, &mut rnl_runtime::diag::Sink::new()).unwrap();
        let bind = Bind { subckt: "inner".into(), params: [("l".to_string(), "3".to_string())].into() };
        for bind in [None, Some(&bind)] {
            assert_eq!(lists(&doc, bind, false), lists(&doc, bind, true));
        }
        // the numbers of the instances of a subcircuit, each with its own
        let (mut params, _) = Params::new(&doc, None);
        let outer = doc.levels.iter().position(|l| l.name == "outer").unwrap();
        let inner = doc.levels.iter().position(|l| l.name == "inner").unwrap();
        let numbers = |params: &mut Params, inst: &str| -> Vec<Option<f64>> {
            let inst = doc.levels[outer].instances.iter().find(|i| i.name == inst).unwrap();
            let actuals = params.actuals(outer, inst);
            params.effective(&actuals, inner).iter().map(|p| p.number).collect()
        };
        assert_eq!(numbers(&mut params, "X1"), [Some(6.0), Some(12.0), Some(12.0)]);
        assert_eq!(numbers(&mut params, "X2"), [Some(1e-6), Some(5.0), Some(5.0)]);
        assert_eq!(numbers(&mut params, "X3"), [Some(1e-6), Some(2e-6), Some(2e-6)]);
        assert_eq!(numbers(&mut params, "X4"), [Some(9.0), Some(18.0), Some(7.0)]);
        // the subcircuit's own, after them, are its defaults
        let own: Vec<Option<f64>> = params.level(inner).iter().map(|p| p.number).collect();
        assert_eq!(own, [Some(1e-6), Some(2e-6), Some(2e-6)]);
        // the parameters that refer to each other have no number, and are told of
        let cyc = doc.levels.iter().position(|l| l.name == "cyc").unwrap();
        let own: Vec<Option<f64>> = params.level(cyc).iter().map(|p| p.number).collect();
        assert_eq!(own, [None, None, Some(1.0)]);
        let (_, notes) = Params::new(&doc, None);
        assert!(notes.iter().any(|n| n.1 == codes::VIEW_PARAMS_CYCLE && n.2.contains("p, r")), "{notes:?}");
    }

    fn eval(text: &str, spectre: bool) -> Option<f64> {
        let mut deep = false;
        let v = evaluate(
            text,
            spectre,
            0,
            &mut |n, _| match n {
                "w" | "W" => Some(2e-6),
                "l" => Some(1e-7),
                _ => None,
            },
            &mut deep,
        );
        assert!(!deep, "{text}");
        v
    }

    fn close(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() <= 1e-12 * b.abs().max(1e-30))
    }

    #[test]
    fn the_powers_and_functions_are_libms() {
        let same =
            |text: &str, want: f64| assert_eq!(eval(text, false).map(f64::to_bits), Some(want.to_bits()), "{text}");
        same("2 ^ 0.3", libm::pow(2.0, 0.3));
        same("1.7 ** 2.9", libm::pow(1.7, 2.9));
        same("pow(3, 0.7)", libm::pow(3.0, 0.7));
        same("pwr(-3, 0.7)", -libm::pow(3.0, 0.7));
        same("exp(0.3)", libm::exp(0.3));
        same("ln(7)", libm::log(7.0));
        same("log(7)", libm::log(7.0));
        same("log10(7)", libm::log10(7.0));
        same("sin(0.7)", libm::sin(0.7));
        same("cos(0.7)", libm::cos(0.7));
        same("tan(0.7)", libm::tan(0.7));
        same("atan(0.7)", libm::atan(0.7));
        same("sinh(0.7)", libm::sinh(0.7));
        same("cosh(0.7)", libm::cosh(0.7));
        same("tanh(0.7)", libm::tanh(0.7));
    }

    #[test]
    fn numbers_with_scale_factors_and_expressions() {
        assert!(close(eval("2u", false), 2e-6));
        assert!(close(eval("1MEG", false), 1e6));
        assert!(close(eval("1m", false), 1e-3));
        assert!(close(eval("10kohm", false), 1e4));
        assert!(close(eval("1M", true), 1e6));
        assert!(close(eval("1m", true), 1e-3));
        assert!(close(eval("1.5e-3", false), 1.5e-3));
        assert!(close(eval("{2*w}", false), 4e-6));
        assert!(close(eval("'w/l'", false), 20.0));
        assert!(close(eval("2^3^2", false), 512.0));
        assert!(close(eval("-2**2", false), -4.0));
        assert!(close(eval("max(1, 3, 2) + sqrt(4)", false), 5.0));
        assert!(close(eval("pwr(-8, 1/3)", false), -2.0));
        // what does not come to a number has none
        assert_eq!(eval("\"text\"", false), None);
        assert_eq!(eval("w > 1u ? 1 : 2", false), None);
        assert_eq!(eval("unknown*2", false), None);
        assert_eq!(eval("myfunc(1)", false), None);
        assert_eq!(eval("(1 + 2", false), None);
        assert_eq!(eval("", false), None);
    }

    /// The number of `text` with no names, and whether it went too deep.
    fn deep(text: &str) -> (Option<f64>, bool) {
        let mut deep = false;
        let v = evaluate(text, false, 0, &mut |_, _| None, &mut deep);
        (v, deep)
    }

    #[test]
    fn expressions_are_evaluated_as_deep_as_the_limit() {
        // the expression is one level, and each pair of parentheses, sign and power one more
        let parens = |n: usize| format!("'{}1{}'", "(".repeat(n), ")".repeat(n));
        assert_eq!(deep(&parens(MOST_DEPTH - 1)), (Some(1.0), false));
        assert_eq!(deep(&parens(MOST_DEPTH)), (None, true));
        let signs = |n: usize| format!("{}1", "-".repeat(n));
        assert_eq!(deep(&signs(MOST_DEPTH - 1)), (Some(-1.0), false));
        assert_eq!(deep(&signs(MOST_DEPTH)), (None, true));
        let powers = |n: usize| vec!["1"; n + 1].join("^");
        assert_eq!(deep(&powers(MOST_DEPTH - 1)), (Some(1.0), false));
        assert_eq!(deep(&powers(MOST_DEPTH)), (None, true));
        // however deep, without running out of stack
        assert_eq!(deep(&parens(100_000)), (None, true));
        assert_eq!(deep(&signs(100_000)), (None, true));
        // and a long flat expression is one level
        assert_eq!(deep(&vec!["1"; 10_000].join("+")), (Some(10_000.0), false));
    }

    #[test]
    fn parameters_are_evaluated_as_deep_as_the_limit_with_their_expressions() {
        // a default that refers to a chain of `n` parameters, each written in `p` parentheses
        let numbers = |n: usize, p: usize| {
            let mut text = String::from(
                "* t
",
            );
            for k in 0..n {
                text += &format!(
                    ".param p{k}='{}p{}{}'
",
                    "(".repeat(p),
                    k + 1,
                    ")".repeat(p)
                );
            }
            text += &format!(
                ".param p{n}=1
.subckt s a b w=p0 v=2
R1 a b 1k
.ends
X1 n1 n2 s
.end
"
            );
            let files = crate::MemoryProvider::new().with("/w/n.sp", &text);
            let doc = crate::read_host("/w/n.sp", None, &files, &mut rnl_runtime::diag::Sink::new()).unwrap();
            let (mut params, notes) = Params::new(&doc, None);
            let s = doc.levels.iter().position(|l| l.name == "s").unwrap();
            let own: Vec<Option<f64>> = params.level(s).iter().map(|q| q.number).collect();
            let told =
                notes.iter().filter(|n| n.1 == codes::VIEW_PARAMS_TOO_DEEP).map(|n| n.2.clone()).collect::<Vec<_>>();
            (own, told)
        };
        // w is one level, each parameter and each pair of parentheses one more, and the 1 at the end
        assert_eq!(numbers(MOST_DEPTH - 2, 0), (vec![Some(1.0), Some(2.0)], vec![]));
        let (own, told) = numbers(MOST_DEPTH - 1, 0);
        assert_eq!(own, [None, Some(2.0)]);
        assert_eq!(told.len(), 1);
        assert!(told[0].starts_with("the parameters w of subcircuit s are evaluated more than 64 deep"), "{told:?}");
        // counted together
        assert_eq!(numbers(MOST_DEPTH / 2 - 1, 1).0, [Some(1.0), Some(2.0)]);
        assert_eq!(numbers(MOST_DEPTH / 2, 1).0, [None, Some(2.0)]);
        // a chain however long, without running out of stack
        assert_eq!(numbers(20_000, 0).0, [None, Some(2.0)]);
    }
}
