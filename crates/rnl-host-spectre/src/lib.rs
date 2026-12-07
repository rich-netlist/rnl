//! Spectre host adapter (standard 2.1–2.6, 6.3, 6.11, 6.12).
//!
//! Reads a Spectre netlist into the runtime's dialect-neutral host model. It covers the
//! structural subset: instances (with or without parentheses), nets, `subckt` and `inline subckt`
//! with their ports, `include` (with `section=`) and library sections, `model` cards and their
//! types, `global`, and the switch between the Spectre and SPICE language modes. It does not
//! evaluate parameters or interpret analyses.
//!
//! Carriers (2.2): in Spectre mode a whole-line comment `//` or `*` in column 1 followed by a
//! space, or a bare one; in SPICE mode `*` as in the SPICE adapter. The first line of a main file
//! that starts in SPICE mode is its title; a file that starts in Spectre mode has none, and reads its
//! first line as a statement, as Spectre does. The first line of any file never carries RNL.
//!
//! Names compare by case (3.6). A backslash escapes the next character of a name, so
//! `D\<3\>` is read as `D<3>` (6.11). Only `0` is ground.

use std::collections::HashMap;

use rnl_runtime::diag::{codes, Loc, Sink};
use rnl_runtime::host::format::{Card, FileRead, Format, Formats, Found, Reading};
use rnl_runtime::host::{Dialect, HostDocument, Instance, Level, LevelId, LevelKind};
use rnl_runtime::records::CarrierLine;
use rnl_runtime::source::Provider;

/// A record in a region written to be encrypted (2.2): Spectre's `protect … unprotect`, and
/// `.prot … .unprot` in SPICE mode.
const PROTECTED: &str =
    "RNL between `protect` and `unprotect` is read, but it is gone once the region is encrypted (2.2)";
const PROTECTED_SPICE: &str =
    "RNL between `.prot` and `.unprot` is read, but it is gone once the region is encrypted (2.2)";

/// The Spectre dialect: names compare by case; `0` is ground.
pub fn dialect() -> Dialect {
    Dialect { name: "spectre".into(), case_sensitive: true, ground_aliases: Vec::new() }
}

/// Built-in primitives: (master, default terminal names, the parameter shown as `${value}`). The
/// `switch` is not among them: its terminals depend on its nodes ([`SWITCH`]).
const PRIMITIVES: [(&str, &[&str], Option<&str>); 15] = [
    ("resistor", &["p", "n"], Some("r")),
    ("capacitor", &["p", "n"], Some("c")),
    ("inductor", &["p", "n"], Some("l")),
    ("vsource", &["p", "n"], Some("dc")),
    ("isource", &["p", "n"], Some("dc")),
    ("diode", &["a", "k"], None),
    ("vcvs", &["p", "n", "cp", "cn"], Some("gain")),
    ("vccs", &["p", "n", "cp", "cn"], Some("gm")),
    ("ccvs", &["p", "n"], Some("rm")),
    ("cccs", &["p", "n"], Some("gain")),
    // its value is its voltage or its current, `v` or `i` (see finish)
    ("bsource", &["p", "n"], None),
    // a switch between p and n, controlled by the voltage between cp and cn, as S of SPICE
    ("relay", &["p", "n", "cp", "cn"], None),
    // its first winding between p1 and n1, its second between p2 and n2, named as the language
    // names those of T and O (6.12)
    ("transformer", &["p1", "n1", "p2", "n2"], None),
    ("port", &["p", "n"], Some("r")),
    // a transmission line, named as T of the language (6.12)
    ("tline", &["p1", "n1", "p2", "n2"], Some("z0")),
];

/// The master of Spectre's switch, `Name (t0 t1 … tn) switch`: a common terminal, t0, and its
/// throws, t1 to tn. It has as many terminals as nodes, named as Spectre numbers them, so that its
/// `position` is the number of a terminal.
const SWITCH: &str = "switch";

/// Device families of model masters (6.12): the default terminal names and the model type.
fn family(master: &str) -> Option<&'static str> {
    let m = master.to_lowercase();
    let mos = [
        "bsim1",
        "bsim2",
        "bsim3",
        "bsim3v3",
        "bsim4",
        "bsim6",
        "bsimbulk",
        "bsimsoi",
        "bsimcmg",
        "bsimimg",
        "b3soipd",
        "mos0",
        "mos1",
        "mos2",
        "mos3",
        "mos9",
        "mos11",
        "mos705",
        "mos902",
        "mos903",
        "psp102",
        "psp103",
        "psp104",
        "pspnqs102",
        "pspnqs103",
        "ekv",
        "hisim",
        "hisim2",
        "hisimhv",
        "hvmos",
        "bta_soi",
        "ucsd_hvmos",
        // also in use, and not in the table of 6.12 yet
        "hisim_hv",
        "utsoi",
        "letisoi",
        "bsimcmg_va",
    ];
    let bjt = [
        "bjt", "bjt500", "bjt503", "bjt504", "bjt504t", "bjt3500", "bjt301", "vbic", "hicum", "hicum0", "hicum2",
        "mextram",
    ];
    if mos.contains(&m.as_str()) {
        Some("mos")
    } else if bjt.contains(&m.as_str()) {
        Some("bjt")
    } else if matches!(m.as_str(), "diode" | "juncap" | "juncap200" | "dio500" | "junb") {
        Some("diode")
    } else if m == "jfet" {
        Some("jfet")
    } else if matches!(m.as_str(), "gaas" | "angelov" | "tom2" | "tom3") {
        // MESFETs and HEMTs: Z of SPICE
        Some("mesfet")
    } else if m == "resistor" || m == "rdiff" || m == "r3" {
        Some("resistor")
    } else if m == "capacitor" {
        Some("capacitor")
    } else if m == "inductor" {
        Some("inductor")
    } else if m == "relay" {
        Some("relay")
    } else {
        None
    }
}

fn family_terminals(f: &str) -> Option<Vec<String>> {
    let t: &[&str] = match f {
        "mos" => &["d", "g", "s", "b"],
        "bjt" => &["c", "b", "e", "s"],
        "diode" => &["a", "k"],
        "jfet" | "mesfet" => &["d", "g", "s"],
        "resistor" | "capacitor" | "inductor" => &["p", "n"],
        "relay" => &["p", "n", "cp", "cn"],
        _ => return None,
    };
    Some(t.iter().map(|s| s.to_string()).collect())
}

/// The model type in the words SPICE uses (10.1): nmos, pmos, npn, pnp, d, r, c, l, sw.
fn family_type(f: &str, params: &[(String, String)]) -> Option<String> {
    let ty = params.iter().find(|(k, _)| k.eq_ignore_ascii_case("type")).map(|(_, v)| v.to_lowercase());
    Some(match f {
        "mos" => match ty.as_deref() {
            Some("p") | Some("pmos") => "pmos".into(),
            _ => "nmos".into(),
        },
        "bjt" => match ty.as_deref() {
            Some("pnp") => "pnp".into(),
            _ => "npn".into(),
        },
        "jfet" => match ty.as_deref() {
            Some("p") | Some("pjf") => "pjf".into(),
            _ => "njf".into(),
        },
        "mesfet" => match ty.as_deref() {
            Some("p") | Some("pmf") => "pmf".into(),
            _ => "nmf".into(),
        },
        "diode" => "d".into(),
        "resistor" => "r".into(),
        "capacitor" => "c".into(),
        "inductor" => "l".into(),
        // a relay, a switch controlled by a voltage: S of SPICE, whose model type is sw
        "relay" => "sw".into(),
        _ => return None,
    })
}

/// Statements whose second word names an analysis or control: not instances.
const ANALYSES: [&str; 44] = [
    "ac",
    "dc",
    "tran",
    "noise",
    "pss",
    "pac",
    "pnoise",
    "pxf",
    "psp",
    "pstb",
    "qpss",
    "qpac",
    "qpnoise",
    "qpxf",
    "qpsp",
    "hb",
    "hbac",
    "hbnoise",
    "hbsp",
    "hbxf",
    "hbstb",
    "sp",
    "stb",
    "xf",
    "info",
    "options",
    "set",
    "shell",
    "alter",
    "altergroup",
    "check",
    "checklimit",
    "montecarlo",
    "sweep",
    "envlp",
    "dcmatch",
    "reliability",
    "sens",
    "fourier",
    "loadpull",
    "pz",
    "sprobe",
    "assert",
    "tdr",
];

/// Statements that are not instances, by their first word.
const DIRECTIVES: [&str; 14] = [
    "parameters",
    "statistics",
    "real",
    "ic",
    "nodeset",
    "save",
    "paramset",
    "ahdl_include",
    "hdl_include",
    "pspice_include",
    "dspf_include",
    "export",
    "function",
    "if",
];

/// Whether a `simulator` statement, lowercased, makes Spectre mode case-insensitive:
/// `insensitive=yes`.
fn insensitive(statement: &str) -> bool {
    statement.split_whitespace().any(|t| t == "insensitive=yes")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Spectre,
    Spice,
}

/// Split a Spectre statement into tokens: the parentheses of a node list are tokens of their own,
/// quoted strings stay whole, a backslash escapes the next character, and a value of a parameter
/// that holds parentheses or brackets, `r=(1k + 2k)`, `v=2*v(a)` or `table=[1 2 3]`, is one token
/// with the name before it.
/// A `name = value`, `name= value` and `name =value` are `name=value`.
/// The `name=value` assignments among tokens, `name = value` with spaces as well.
fn assignments(toks: &[String]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut k = 0;
    while k < toks.len() {
        let t = &toks[k];
        if let Some((name, value)) = t.split_once('=').filter(|(n, _)| !n.is_empty()) {
            if !value.is_empty() {
                out.push((name.to_string(), value.to_string()));
                k += 1;
            } else if let Some(v) = toks.get(k + 1) {
                out.push((name.to_string(), v.clone()));
                k += 2;
            } else {
                k += 1;
            }
        } else if toks.get(k + 1).is_some_and(|e| e == "=") && k + 2 < toks.len() {
            out.push((t.clone(), toks[k + 2].clone()));
            k += 3;
        } else {
            k += 1;
        }
    }
    out
}

fn tokens(s: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut chars = s.chars().peekable();
    let push = |cur: &mut String, out: &mut Vec<String>| {
        if !cur.is_empty() {
            out.push(std::mem::take(cur));
        }
    };
    // a group in parentheses or brackets, with what is nested in it, to the end of the group
    let group = |open: char, close: char, cur: &mut String, chars: &mut std::iter::Peekable<std::str::Chars>| {
        // the opening one is read already
        let mut depth = 1usize;
        let mut quoted = false;
        for n in chars.by_ref() {
            cur.push(n);
            if n == '"' {
                quoted = !quoted;
            } else if !quoted && n == open {
                depth += 1;
            } else if !quoted && n == close {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
        }
    };
    while let Some(c) = chars.next() {
        // in the value of a parameter: the token being read has its `=`, or the token before is one
        let in_value = cur.contains('=') || out.last().is_some_and(|t| t == "=");
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            '"' => {
                cur.push('"');
                for n in chars.by_ref() {
                    cur.push(n);
                    if n == '"' {
                        break;
                    }
                }
            }
            '(' if in_value => {
                cur.push('(');
                group('(', ')', &mut cur, &mut chars);
            }
            '[' => {
                cur.push('[');
                group('[', ']', &mut cur, &mut chars);
            }
            '(' | ')' => {
                push(&mut cur, &mut out);
                out.push(c.to_string());
            }
            c if c.is_whitespace() => push(&mut cur, &mut out),
            _ => cur.push(c),
        }
    }
    push(&mut cur, &mut out);
    // `name = value`, `name= value`, `name =value`
    let mut joined: Vec<String> = Vec::new();
    let mut k = 0;
    while k < out.len() {
        let t = &out[k];
        if t == "=" && !joined.is_empty() && k + 1 < out.len() {
            let last = joined.pop().unwrap();
            joined.push(format!("{last}={}", out[k + 1]));
            k += 2;
        } else if t.starts_with('=') && t.len() > 1 && !joined.is_empty() {
            let last = joined.pop().unwrap();
            joined.push(format!("{last}{t}"));
            k += 1;
        } else if t.ends_with('=') && t.len() > 1 && k + 1 < out.len() && out[k + 1] != "(" && out[k + 1] != ")" {
            joined.push(format!("{t}{}", out[k + 1]));
            k += 2;
        } else {
            joined.push(t.clone());
            k += 1;
        }
    }
    joined
}

/// Remove an end-of-line comment: `//` after whitespace.
fn strip_comment(s: &str) -> String {
    // a comment begins at a `//`
    if !s.contains("//") {
        return s.trim().to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let mut in_str = false;
    for k in 0..chars.len() {
        if chars[k] == '"' {
            in_str = !in_str;
        }
        if !in_str && chars[k] == '/' && chars.get(k + 1) == Some(&'/') && (k == 0 || chars[k - 1].is_whitespace()) {
            return chars[..k].iter().collect::<String>().trim().to_string();
        }
    }
    s.trim().to_string()
}

fn unquote(s: &str) -> String {
    s.trim_matches(|c| c == '"' || c == '\'').to_string()
}

struct Model {
    master: String,
    params: Vec<(String, String)>,
}

/// The Spectre format: Spectre's adapter. It claims a file that its lines tell is Spectre's
/// ([`rnl_runtime::host::scan`]): one whose first line that only one language reads is Spectre's,
/// one with a `simulator lang=` statement, as the PDKs write their model libraries, and a `.scs`
/// file that no line decides. A package file and a file of a hardware description language are
/// not claimed, whatever their lines.
pub struct Spectre;

/// What the Spectre format keeps across its files while they are read.
#[derive(Default)]
struct Kept {
    /// The `model` statements, by name.
    models: HashMap<String, Model>,
    /// The type of each `.model` card read in SPICE mode, by lower case name.
    spice_models: HashMap<String, String>,
    /// The elements read in SPICE mode whose nodes wait for the model names: level, index, plain tokens.
    pending_spice: Vec<(LevelId, usize, Vec<String>)>,
}

impl Format for Spectre {
    fn name(&self) -> &'static str {
        "spectre"
    }

    fn title(&self) -> &'static str {
        "Spectre"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["scs"]
    }

    fn dialect(&self) -> Dialect {
        dialect()
    }

    fn claims(&self, path: &str, text: &str) -> bool {
        // their `//` remarks are no Spectre
        if rnl_runtime::host::text::language(path).is_some() || rnl_runtime::host::package::Package.claims(path, text) {
            return false;
        }
        rnl_runtime::host::scan::scan(path, text).spectre()
    }

    fn read_file(&self, cx: &mut Reading, file: &FileRead) {
        let mode = start_mode(file.path, file.text);
        Reader { cx }.read_file(file.path, file.text, file.level, file.circ, file.main, mode, file.stack, file.section);
    }

    fn finish(&self, cx: &mut Reading) {
        finish(cx);
    }
}

/// Reads the Spectre files of a reading.
struct Reader<'r, 'a> {
    cx: &'r mut Reading<'a>,
}

struct State {
    mode: Mode,
    /// Spectre mode reads its keywords in any case: `simulator lang=spectre insensitive=yes`.
    /// Otherwise it is case-sensitive and its keywords are lowercase.
    insensitive: bool,
    cur: LevelId,
    circ: LevelId,
    stack: Vec<(LevelId, LevelId, Mode)>,
}

impl Reader<'_, '_> {
    /// Read one file. `section`: read only this library section.
    #[allow(clippy::too_many_arguments)]
    fn read_file(
        &mut self,
        path: &str,
        text: &str,
        level: LevelId,
        circ: LevelId,
        main: bool,
        mode: Mode,
        stack: &[String],
        section: Option<&str>,
    ) {
        let fname = self.cx.display(path);
        if !self.cx.doc.sources.iter().any(|(f, _)| *f == fname) {
            self.cx.doc.sources.push((fname.clone(), text.to_string()));
        }
        let lines: Vec<&str> = text.lines().map(|l| l.trim_end_matches('\r')).collect();
        let mut st = State { mode, insensitive: false, cur: level, circ, stack: Vec::new() };
        let mut run: Vec<CarrierLine> = Vec::new();
        let mut pending: Option<(u32, String)> = None;
        // a `.subckt` read in SPICE mode whose `+` lines add ports, until its parameters begin
        let mut subckt_more: Option<LevelId> = None;
        // that `.subckt` statement, its `+` lines joined, for its parameters
        let mut subckt_text: Option<(LevelId, String)> = None;
        let mut continued = rnl_host_spice::Continued::default();
        let mut regions = rnl_host_spice::regions::Regions::default();
        let mut in_section = section.is_none();
        let mut skip_section: Option<(String, u32)> = None;
        // a region written to be encrypted, while in it: the line that opens it, and the warning
        // for a record there (2.2)
        let mut protect: Option<(u32, &str)> = None;
        // a run of lines read in SPICE mode, while in it: the line after which it began, 0 from
        // the start of the file (`HostDocument::spice_mode`)
        let mut spice = (mode == Mode::Spice).then_some(0);
        let n = lines.len();
        let mut idx = 0usize;
        let mut ended = false;
        let mut compatibility_hint = false;
        while idx < n {
            spice_mode(&mut spice, st.mode, idx as u32, &fname, &mut self.cx.doc.spice_mode);
            let raw = lines[idx];
            let no = idx as u32 + 1;
            idx += 1;
            let stripped = raw.trim();
            if !compatibility_hint {
                compatibility_hint =
                    rnl_host_spice::hint_comment_compatibility(raw, st.mode == Mode::Spectre, &fname, no, self.cx.sink);
            }
            if no == 1 {
                if raw.contains("@RNL") {
                    let message = "the first line of a file is not read as RNL (2.2)";
                    let diagnostic =
                        self.cx.sink.warning(codes::HOST_RNL_ON_FIRST_LINE, message, Some(Loc::line(&fname, 1)));
                    self.cx.doc.note_diagnostic(
                        diagnostic,
                        self.cx.sink.get(diagnostic),
                        level,
                        rnl_runtime::host::diagnostics::Detail::FirstLine,
                    );
                }
                // the first line of a main file that starts in SPICE mode is its title; an included file
                // has none (S1 p51, p89), nor has a file that starts in Spectre mode, whose first line
                // Spectre reads as a statement (2.2). Encryption pragmas are meaningful even on a file's
                // first comment line.
                if (main && mode == Mode::Spice) || raw.starts_with('*') || raw.starts_with("//") {
                    if raw.trim_start().starts_with("//") {
                        regions.skip(raw, no, false, main, &fname, self.cx.sink);
                    }
                    continue;
                }
            }
            if ended {
                if raw.contains("@RNL") {
                    let message = "RNL after `.end` of the main file is not read (2.2)";
                    self.cx.sink.warning(codes::HOST_RNL_AFTER_END, message, Some(Loc::line(&fname, no)));
                }
                continue;
            }
            // library sections (Spectre `section`, SPICE `.lib`)
            if section.is_some() || skip_section.is_some() {
                // A section may set a different language from the surrounding file.
                let card = if stripped.starts_with('.') {
                    rnl_host_spice::strip_inline_comment(stripped)
                } else {
                    strip_comment(stripped)
                };
                let words: Vec<&str> = card.split_whitespace().collect();
                // `.lib` and `.endl` of SPICE in any case; `section` and `endsection` of Spectre in
                // lowercase, unless Spectre mode is case-insensitive
                let head = words.first().copied().unwrap_or("");
                let first =
                    if head.starts_with('.') || st.insensitive { head.to_lowercase() } else { head.to_string() };
                if let Some((name, start)) = &skip_section {
                    if (first == "endsection" || first == ".endl")
                        && words.get(1).is_none_or(|w| w.eq_ignore_ascii_case(name))
                    {
                        self.cx.doc.unselected_sections.push((level, *start, no));
                        skip_section = None;
                    } else if raw.contains("@RNL") {
                        let diagnostic = self.cx.sink.warning(
                            codes::HOST_RNL_IN_UNSELECTED_SECTION,
                            "RNL in a library section that is not selected is not read (2.2)",
                            Some(Loc::line(&fname, no)),
                        );
                        self.cx.doc.note_diagnostic(
                            diagnostic,
                            self.cx.sink.get(diagnostic),
                            level,
                            rnl_runtime::host::diagnostics::Detail::UnselectedSection,
                        );
                    }
                    continue;
                }
                if !in_section {
                    let opens = (first == "section" || first == ".lib") && words.len() == 2;
                    if opens && section.is_some_and(|s| s.eq_ignore_ascii_case(words[1])) {
                        in_section = true;
                        self.cx.doc.levels[level].section_lines.get_or_insert((no, 0));
                        // each section sets its own language; it starts in SPICE mode (S1 p498)
                        st.mode = if first == "section" { Mode::Spectre } else { Mode::Spice };
                    } else if raw.contains("@RNL") {
                        let diagnostic = self.cx.sink.warning(
                            codes::HOST_RNL_OUTSIDE_SELECTED_SECTION,
                            "RNL outside the selected library section is not read (2.2)",
                            Some(Loc::line(&fname, no)),
                        );
                        self.cx.doc.note_diagnostic(
                            diagnostic,
                            self.cx.sink.get(diagnostic),
                            level,
                            rnl_runtime::host::diagnostics::Detail::OutsideSection,
                        );
                    }
                    continue;
                }
            }
            if regions.skip(raw, no, st.mode == Mode::Spectre, main, &fname, self.cx.sink) {
                self.flush(&mut run, &fname, st.cur);
                subckt_more = None;
                self.subckt_params(subckt_text.take());
                if let Some((pl, pt)) = pending.take() {
                    self.spice_statement(&pt, pl, &fname, path, &mut st, stack);
                }
                continue;
            }
            // a `section` statement begins with its keyword
            if st.mode == Mode::Spectre && section.is_none() && stripped.starts_with("section") {
                let card = strip_comment(stripped);
                let words: Vec<&str> = card.split_whitespace().collect();
                if words.first() == Some(&"section") && words.len() == 2 {
                    self.flush(&mut run, &fname, st.cur);
                    skip_section = Some((words[1].to_string(), no));
                    continue;
                }
            }
            // carriers
            let carrier_rest = match st.mode {
                Mode::Spectre => {
                    raw.strip_prefix("//").map(|r| (r, 2)).or_else(|| raw.strip_prefix('*').map(|r| (r, 1)))
                }
                Mode::Spice => raw.strip_prefix('*').map(|r| (r, 1)),
            };
            if let Some((rest, col)) = carrier_rest {
                if rest.trim().is_empty() || rest.starts_with(' ') {
                    // in SPICE mode, a comment line within a statement, as the SPICE adapter says (2.2)
                    let within = pending.is_some() || subckt_more.is_some();
                    if st.mode == Mode::Spice && within && continued.after(&lines, idx - 1) {
                        self.cx.sink.warning(
                            codes::HOST_COMMENT_IN_STATEMENT,
                            rnl_host_spice::COMMENT_IN_A_STATEMENT,
                            Some(Loc::line(&fname, no)),
                        );
                    }
                    if let Some((_, warning)) = protect.filter(|_| rest.contains("@RNL")) {
                        self.cx.sink.warning(codes::HOST_RNL_IN_PROTECTED_REGION, warning, Some(Loc::line(&fname, no)));
                    }
                    run.push(CarrierLine { line: no, content: rest.to_string(), col });
                    continue;
                }
                self.flush(&mut run, &fname, st.cur);
                if raw.contains("@RNL") {
                    self.cx.sink.warning(codes::HOST_CARRIER_NO_SPACE,
                        "no space after the comment marker: this line is not a carrier and its @RNL is not a record entry (2.2)",
                        Some(Loc::line(&fname, no)),
                    );
                }
                continue;
            }
            self.flush(&mut run, &fname, st.cur);
            if stripped.is_empty() {
                continue;
            }
            if no != 1 && raw.contains("@RNL") {
                self.cx.sink.warning(
                    codes::HOST_RNL_IN_HOST_STATEMENT,
                    "@RNL in an end-of-line comment or a host statement is host text (2.2)",
                    Some(Loc::line(&fname, no)),
                );
            }
            if st.mode == Mode::Spice {
                if let Some(cont) = stripped.strip_prefix('+') {
                    if let Some(p) = pending.as_mut() {
                        p.1.push(' ');
                        p.1.push_str(cont);
                    } else {
                        if let Some(sub) = subckt_more {
                            let toks = rnl_host_spice::subckt_tokens(cont);
                            let toks: Vec<&str> = toks.iter().map(String::as_str).collect();
                            let (ports, params) = rnl_host_spice::subckt_ports(&toks);
                            self.cx.doc.levels[sub].ports.extend(ports);
                            if params {
                                subckt_more = None;
                            }
                        }
                        if let Some((_, text)) = subckt_text.as_mut() {
                            text.push(' ');
                            text.push_str(&rnl_host_spice::strip_inline_comment(cont));
                        }
                    }
                    continue;
                }
                subckt_more = None;
                self.subckt_params(subckt_text.take());
                if let Some((pl, pt)) = pending.take() {
                    self.spice_statement(&pt, pl, &fname, path, &mut st, stack);
                }
                let low = stripped.to_lowercase();
                let first = low.split_whitespace().next().unwrap_or("");
                match first {
                    ".end" => {
                        if main {
                            self.cx.doc.levels[level].end_line = no;
                            ended = true;
                        }
                        continue;
                    }
                    ".endl" => {
                        if section.is_some() {
                            in_section = false;
                            self.cx.doc.levels[level].close_section(no);
                        }
                        continue;
                    }
                    ".lib" => {
                        let card = rnl_host_spice::strip_inline_comment(stripped);
                        let toks = rnl_host_spice::quoted_words(&card);
                        if toks.len() < 2 {
                            self.cx.doc.note_input_diagnostic(
                                level,
                                rnl_runtime::host::diagnostics::InputIssue::MissingOperand {
                                    directive: ".lib".into(),
                                    operand: "a section name, or a filename and section",
                                },
                                Loc::line(&fname, no),
                            );
                        } else if toks.len() == 2 {
                            skip_section = Some((toks[1].clone(), no));
                        } else if toks.len() >= 3 {
                            self.cx.include(&toks[1], Some(&toks[2]), no, &fname, path, st.cur, st.circ, stack, true);
                        }
                        continue;
                    }
                    ".subckt" => {
                        let toks = rnl_host_spice::subckt_tokens(stripped);
                        let toks: Vec<&str> = toks.iter().map(String::as_str).collect();
                        let name = toks.get(1).copied().unwrap_or("?");
                        let (ports, params) = rnl_host_spice::subckt_ports(&toks[2.min(toks.len())..]);
                        self.open_subckt(name, ports, &fname, path, no, &mut st, false);
                        subckt_more = (!params).then_some(st.cur);
                        subckt_text = Some((st.cur, rnl_host_spice::strip_inline_comment(stripped)));
                        continue;
                    }
                    ".ends" => {
                        if st.stack.is_empty() {
                            self.cx.doc.note_input_diagnostic(
                                level,
                                rnl_runtime::host::diagnostics::InputIssue::UnmatchedEnd(stripped.into()),
                                Loc::line(&fname, no),
                            );
                        }
                        self.cx.doc.levels[st.cur].end_line = no;
                        self.close_subckt(&mut st);
                        continue;
                    }
                    "simulator" => {
                        if low.contains("spectre") {
                            st.mode = Mode::Spectre;
                            self.set_insensitive(&mut st, insensitive(&low));
                        }
                        continue;
                    }
                    ".prot" | ".protect" => {
                        protect.get_or_insert((no, PROTECTED_SPICE));
                        continue;
                    }
                    ".unprot" | ".unprotect" => {
                        if let Some((start, _)) = protect.take() {
                            self.cx.doc.protected.push((fname.clone(), start, no));
                        }
                        continue;
                    }
                    _ => {}
                }
                pending = Some((no, stripped.to_string()));
                continue;
            }
            self.subckt_params(subckt_text.take());
            // Spectre mode: join `\` and `+` continuations
            let mut stmt = strip_comment(stripped);
            let mut last = no;
            loop {
                if stmt.ends_with('\\') {
                    stmt.pop();
                    if idx < n {
                        stmt.push(' ');
                        if !compatibility_hint {
                            compatibility_hint = rnl_host_spice::hint_comment_compatibility(
                                lines[idx],
                                true,
                                &fname,
                                idx as u32 + 1,
                                self.cx.sink,
                            );
                        }
                        stmt.push_str(&strip_comment(lines[idx].trim()));
                        last = idx as u32 + 1;
                        idx += 1;
                        continue;
                    }
                }
                if idx < n && lines[idx].trim_start().starts_with('+') {
                    stmt.push(' ');
                    if !compatibility_hint {
                        compatibility_hint = rnl_host_spice::hint_comment_compatibility(
                            lines[idx],
                            true,
                            &fname,
                            idx as u32 + 1,
                            self.cx.sink,
                        );
                    }
                    stmt.push_str(&strip_comment(lines[idx].trim_start()[1..].trim()));
                    last = idx as u32 + 1;
                    idx += 1;
                    continue;
                }
                break;
            }
            if last != no && regions.skip(&stmt, no, true, main, &fname, self.cx.sink) {
                continue;
            }
            match stmt.split_whitespace().next() {
                Some("protect" | "prot") => {
                    protect.get_or_insert((no, PROTECTED));
                    continue;
                }
                Some("unprotect" | "unprot") => {
                    if let Some((start, _)) = protect.take() {
                        self.cx.doc.protected.push((fname.clone(), start, no));
                    }
                    continue;
                }
                _ => {}
            }
            if self.spectre_statement(&stmt, no, &fname, path, &mut st, stack, section) == Some(true) {
                in_section = false;
                self.cx.doc.levels[level].close_section(no);
            }
        }
        self.flush(&mut run, &fname, st.cur);
        self.subckt_params(subckt_text.take());
        if let Some((pl, pt)) = pending.take() {
            self.spice_statement(&pt, pl, &fname, path, &mut st, stack);
        }
        self.cx.doc.excluded.extend(regions.finish(&fname, n as u32 + 1, self.cx.sink));
        if let Some((_, start)) = skip_section {
            self.cx.doc.unselected_sections.push((level, start, n as u32 + 1));
        }
        if let Some((start, _)) = protect {
            self.cx.doc.protected.push((fname.clone(), start, n as u32 + 1));
            let directive = lines[start as usize - 1].split_whitespace().next().unwrap_or("protect").to_string();
            self.cx.doc.note_input_diagnostic(
                level,
                rnl_runtime::host::diagnostics::InputIssue::UnclosedProtection(directive),
                Loc::line(&fname, start),
            );
        }
        spice_mode(&mut spice, st.mode, idx as u32, &fname, &mut self.cx.doc.spice_mode);
        if let Some(from) = spice {
            self.cx.doc.spice_mode.push((fname.clone(), from, n as u32 + 1));
        }
        if !st.stack.is_empty() {
            let diagnostic = self.cx.sink.error(
                codes::HOST_SUBCKT_NO_ENDS,
                "a subcircuit has no `ends`",
                Some(Loc::line(&fname, n as u32)),
            );
            let open = st
                .stack
                .iter()
                .skip(1)
                .map(|(current, _, _)| *current)
                .chain(std::iter::once(st.cur))
                .map(|id| {
                    let subcircuit = &self.cx.doc.levels[id];
                    (subcircuit.name.clone(), Loc::line(&subcircuit.file, subcircuit.line))
                })
                .collect();
            self.cx.doc.note_diagnostic(
                diagnostic,
                self.cx.sink.get(diagnostic),
                level,
                rnl_runtime::host::diagnostics::Detail::UnclosedSubcircuits(open),
            );
        }
        if let Some(name) = section.filter(|_| self.cx.doc.levels[level].section_lines.is_none()) {
            let diagnostic = self.cx.sink.error(
                codes::HOST_SECTION_NOT_FOUND,
                format!("the selected library section {name} was not found; no records can be written there (2.2)"),
                Some(Loc::line(&fname, 1)),
            );
            let include = self.cx.doc.levels[level].include_site.clone();
            self.cx.doc.note_diagnostic(
                diagnostic,
                self.cx.sink.get(diagnostic),
                level,
                rnl_runtime::host::diagnostics::Detail::MissingSection {
                    name: name.into(),
                    file: fname.clone(),
                    include,
                },
            );
        }
        if self.cx.doc.levels[level].end_line == 0 {
            self.cx.doc.levels[level].end_line = n as u32 + 1;
        }
        self.cx.doc.levels[level].close_section(n as u32 + 1);
    }

    fn flush(&mut self, run: &mut Vec<CarrierLine>, fname: &str, level: LevelId) {
        if run.is_empty() {
            return;
        }
        self.cx.scan_records(run, fname, level);
        run.clear();
    }

    /// Give a subcircuit read in SPICE mode the parameters its `.subckt` statement writes.
    fn subckt_params(&mut self, statement: Option<(LevelId, String)>) {
        if let Some((sub, text)) = statement {
            self.cx.doc.levels[sub].params = rnl_host_spice::subckt_params(&text);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn open_subckt(
        &mut self,
        name: &str,
        ports: Vec<String>,
        fname: &str,
        path: &str,
        no: u32,
        st: &mut State,
        spectre: bool,
    ) {
        let mut lv = Level::new(LevelKind::Subckt, name, fname, path);
        lv.circuit = true;
        lv.line = no;
        lv.case_sensitive = spectre || self.cx.doc.rules(fname).case_sensitive;
        // a subcircuit read where Spectre ignores case ignores it in all its names (3.6)
        if spectre && st.insensitive {
            lv.case_sensitive = false;
            lv.ignores_case = true;
        }
        lv.ports = ports;
        let parent = match self.cx.doc.subckt_nested_too_deep(st.cur) {
            Some(instead) => {
                let message = self.cx.doc.subckt_too_deep_message(name, instead);
                self.cx.sink.error(codes::HOST_SUBCKT_TOO_DEEP, message, Some(Loc::line(fname, no)));
                instead
            }
            None => st.cur,
        };
        let id = self.cx.doc.add_level(lv, Some(parent));
        self.cx.doc.add_subckt(id);
        st.stack.push((st.cur, st.circ, st.mode));
        st.cur = id;
        st.circ = id;
    }

    /// `simulator lang=spectre`, with `insensitive=yes` or without: what follows in Spectre mode
    /// compares names without case or by case, and the circuit whose statement it is ignores case
    /// from then on (3.6).
    fn set_insensitive(&mut self, st: &mut State, on: bool) {
        st.insensitive = on;
        if on {
            let circuit = &mut self.cx.doc.levels[st.circ];
            circuit.case_sensitive = false;
            circuit.ignores_case = true;
        }
    }

    fn close_subckt(&mut self, st: &mut State) {
        if let Some((c, k, _m)) = st.stack.pop() {
            st.cur = c;
            st.circ = k;
        }
    }

    /// One Spectre statement; returns Some(true) at the end of the selected section.
    #[allow(clippy::too_many_arguments)]
    fn spectre_statement(
        &mut self,
        stmt: &str,
        no: u32,
        fname: &str,
        path: &str,
        st: &mut State,
        stack: &[String],
        section: Option<&str>,
    ) -> Option<bool> {
        let toks = tokens(stmt);
        let first = toks.first()?.clone();
        // Spectre is case-sensitive and its keywords are lowercase: `Model` or `Include` names an
        // instance, as `IF` does; with `insensitive=yes` they are keywords in any case
        let low = if st.insensitive { first.to_lowercase() } else { first.clone() };
        match low.as_str() {
            "simulator" => {
                let lower = stmt.to_lowercase();
                if lower.contains("spice") && !lower.contains("spectre") {
                    st.mode = Mode::Spice;
                } else {
                    self.set_insensitive(st, insensitive(&lower));
                }
                return None;
            }
            "include" => {
                let Some(target) = toks.get(1).map(|t| unquote(t)) else {
                    self.cx.doc.note_input_diagnostic(
                        st.cur,
                        rnl_runtime::host::diagnostics::InputIssue::MissingOperand {
                            directive: "include".into(),
                            operand: "a filename",
                        },
                        Loc::line(fname, no),
                    );
                    return None;
                };
                // the section's name may be in quotes, `section="tt"`, as the filename may
                let sec = toks.iter().skip(2).find_map(|t| t.strip_prefix("section=").map(unquote));
                // the mode comes back after the include (S1 p89)
                self.cx.include(&target, sec.as_deref(), no, fname, path, st.cur, st.circ, stack, true);
                return None;
            }
            "ahdl_include" => {
                // a Verilog-A file, read once the version of this file is known (2.9)
                if let Some(target) = toks.get(1).map(|t| unquote(t)) {
                    let master = toks.iter().position(|t| t == "-master").and_then(|k| toks.get(k + 1));
                    let master = master.map(|t| unquote(t));
                    self.cx.include_hdl(&target, master.as_deref(), no, fname, path, st.cur);
                }
                return None;
            }
            "library" | "endlibrary" => return None,
            "section" => return None,
            "endsection" => return Some(section.is_some()),
            "global" => {
                for t in toks.iter().skip(1) {
                    self.cx.doc.add_global_at(t, fname, no);
                }
                return None;
            }
            "model" => {
                if toks.len() >= 3 {
                    let name = toks[1].clone();
                    let master = toks[2].clone();
                    let params: Vec<(String, String)> = toks[3..]
                        .iter()
                        .filter_map(|t| t.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())))
                        .collect();
                    // binned models `nch.1`, `nch.2` stand for `nch`, and an instance may write either
                    let mtype = family(&master).and_then(|f| family_type(f, &params));
                    let mut names = vec![name.clone()];
                    if let Some((b, k)) = name.rsplit_once('.') {
                        if !b.is_empty() && !k.is_empty() && k.chars().all(|c| c.is_ascii_digit()) {
                            names.push(b.to_string());
                        }
                    }
                    for n in names {
                        let card = Card {
                            name: n.clone(),
                            mtype: mtype.clone(),
                            format: "spectre",
                            case_sensitive: !st.insensitive,
                            file: fname.to_string(),
                            line: no,
                        };
                        self.cx.add_card(card, false);
                        let model = Model { master: master.clone(), params: params.clone() };
                        self.cx.state::<Kept>().models.entry(n).or_insert(model);
                    }
                }
                return None;
            }
            "subckt" | "inline" => {
                let rest: Vec<&String> = toks.iter().skip(if low == "inline" { 2 } else { 1 }).collect();
                let name = rest.first().map(|s| s.as_str()).unwrap_or("?").to_string();
                let ports: Vec<String> = rest
                    .iter()
                    .skip(1)
                    .filter(|t| t.as_str() != "(" && t.as_str() != ")" && !t.contains('='))
                    .map(|t| t.to_string())
                    .collect();
                self.open_subckt(&name, ports, fname, path, no, st, true);
                return None;
            }
            "ends" => {
                if st.stack.is_empty() {
                    self.cx.doc.note_input_diagnostic(
                        st.cur,
                        rnl_runtime::host::diagnostics::InputIssue::UnmatchedEnd(stmt.into()),
                        Loc::line(fname, no),
                    );
                }
                self.cx.doc.levels[st.cur].end_line = no;
                self.close_subckt(st);
                return None;
            }
            _ => {}
        }
        if low == "parameters" {
            // in a subcircuit, its parameters with their defaults; elsewhere, values set (S1 p83)
            let set = assignments(&toks[1..]);
            let level = &mut self.cx.doc.levels[st.cur];
            if level.kind == LevelKind::Subckt {
                level.params.extend(set);
            } else {
                level.param_statements.extend(set);
            }
            return None;
        }
        // Spectre is case-sensitive: `if` opens a conditional, `IF` names an instance.
        if DIRECTIVES.contains(&low.as_str()) || first.starts_with('}') || first.starts_with('{') {
            return None;
        }
        // an instance: `name (nodes) master params` or `name nodes master params`
        let name = first;
        let (nodes, master, rest): (Vec<String>, String, Vec<String>) = if toks.get(1).map(|s| s.as_str()) == Some("(")
        {
            let close = toks.iter().position(|t| t == ")")?;
            let nodes = toks[2..close].to_vec();
            let master = toks.get(close + 1)?.clone();
            (nodes, master, toks[close + 2.min(toks.len() - close - 1)..].to_vec())
        } else {
            let k = toks.iter().position(|t| t.contains('=')).unwrap_or(toks.len());
            if k < 2 {
                return None;
            }
            let master = toks[k - 1].clone();
            (toks[1..k - 1].to_vec(), master, toks[k..].to_vec())
        };
        // an analysis is a keyword of Spectre mode, in its case unless the mode is case-insensitive:
        // `X1 (a b) AC` instantiates a subcircuit `AC`, as `IF` names an instance
        let analysis = if st.insensitive { master.to_lowercase() } else { master.clone() };
        if ANALYSES.contains(&analysis.as_str()) {
            return None;
        }
        // a coupling of two inductors by their names, `K1 mutual_inductor ind1=L1 ind2=L2`, has no
        // nodes and no symbol, as K of SPICE has none: it is no instance
        if master == "mutual_inductor" {
            return None;
        }
        let params: Vec<(String, String)> =
            rest.iter().filter_map(|t| t.split_once('=').map(|(k, v)| (k.to_string(), v.to_string()))).collect();
        let inst = Instance {
            name: name.clone(),
            letter: None,
            nodes,
            model: Some(master),
            value: None,
            params,
            file: fname.to_string(),
            line: no,
            case_sensitive: !st.insensitive,
            ..Instance::default()
        };
        self.add_instance(inst, st, fname, no, None);
        None
    }

    fn spice_statement(&mut self, text: &str, no: u32, fname: &str, path: &str, st: &mut State, stack: &[String]) {
        let body = rnl_host_spice::strip_inline_comment(text);
        if body.is_empty() {
            return;
        }
        let low = body.to_lowercase();
        let first = low.split_whitespace().next().unwrap_or("");
        if first.starts_with(".inc") {
            if let Some(target) = rnl_host_spice::quoted_words(&body).get(1) {
                self.cx.include(target, None, no, fname, path, st.cur, st.circ, stack, true);
            } else {
                self.cx.doc.note_input_diagnostic(
                    st.cur,
                    rnl_runtime::host::diagnostics::InputIssue::MissingOperand {
                        directive: first.into(),
                        operand: "a filename",
                    },
                    Loc::line(fname, no),
                );
            }
            return;
        }
        if first == "ahdl_include" {
            // in SPICE mode too (2.9); the line is still the element it has been read as. A name in
            // quotes may hold spaces, as in Spectre mode and in a SPICE `.include`
            let toks = rnl_host_spice::quoted_words(&body);
            if let Some(target) = toks.get(1) {
                let master = toks.iter().position(|t| t == "-master").and_then(|k| toks.get(k + 1));
                self.cx.include_hdl(target, master.map(String::as_str), no, fname, path, st.cur);
            }
        }
        if first == ".hdl" {
            // a Verilog-A file, as in a SPICE file (2.9)
            if let Some(target) = rnl_host_spice::quoted_words(&body).get(1) {
                self.cx.include_hdl(target, None, no, fname, path, st.cur);
            }
            return;
        }
        if first == ".model" {
            let models = &mut self.cx.state::<Kept>().spice_models;
            rnl_host_spice::register_model(models, &body);
            let cards: Vec<(String, Option<String>)> = rnl_host_spice::card_names(&body)
                .into_iter()
                .map(|n| (n.clone(), models.get(&n.to_lowercase()).cloned()))
                .collect();
            for (k, (name, mtype)) in cards.into_iter().enumerate() {
                // a card read in SPICE mode is found by any case, as the SPICE adapter finds it
                let card =
                    Card { name, mtype, format: "spectre", case_sensitive: false, file: fname.to_string(), line: no };
                self.cx.add_card(card, k == 0);
            }
            return;
        }
        if first == ".global" {
            for t in body.split_whitespace().skip(1) {
                self.cx.doc.add_global_at(t, fname, no);
            }
            return;
        }
        if first == ".param" || first == ".params" {
            self.cx.doc.levels[st.cur].param_statements.extend(rnl_host_spice::param_statement(&body));
            return;
        }
        if body.starts_with('.') {
            return;
        }
        if first.starts_with('k') {
            let name = body.split_whitespace().next().unwrap_or(first).to_string();
            self.cx.doc.note_input_diagnostic(
                st.cur,
                rnl_runtime::host::diagnostics::InputIssue::UnsupportedCoupling(name),
                Loc::line(fname, no),
            );
        }
        let Some(el) = rnl_host_spice::parse_element(&body, fname, no, self.cx.sink) else { return };
        let needs = rnl_host_spice::needs_models(el.inst.letter);
        self.add_instance(el.inst, st, fname, no, if needs { Some(el.plain) } else { None });
    }

    /// Add an instance to the circuit `st.circ`, read through the file level of `st.cur` (2.8, 6.1).
    fn add_instance(&mut self, mut inst: Instance, st: &State, fname: &str, no: u32, plain: Option<Vec<String>>) {
        let circ = st.circ;
        if !self.cx.doc.levels[circ].circuit {
            return;
        }
        inst.file_level = Some(self.cx.doc.file_level(st.cur));
        let lv = &mut self.cx.doc.levels[circ];
        if !self.cx.names.entry(circ).or_default().insert(lv.name_key(&inst.name)) {
            let first = lv.inst(&inst.name).map(|index| {
                let instance = &lv.instances[index];
                Loc::line(&instance.file, instance.line)
            });
            let diagnostic = self.cx.sink.error(
                codes::HOST_ELEMENT_DEFINED_TWICE,
                format!("instance {} is defined twice", inst.name),
                Some(Loc::line(fname, no)),
            );
            if let Some(first) = first {
                self.cx.doc.note_diagnostic(
                    diagnostic,
                    self.cx.sink.get(diagnostic),
                    inst.file_level.unwrap(),
                    rnl_runtime::host::diagnostics::Detail::DuplicateInstance { name: inst.name.clone(), first },
                );
            }
            return;
        }
        inst.order = lv.instances.len();
        lv.instances.push(inst);
        if let Some(p) = plain {
            let k = lv.instances.len() - 1;
            self.cx.state::<Kept>().pending_spice.push((circ, k, p));
        }
    }
}

/// After every file is read: what each master of the Spectre files is (6.12, 10.1, 13.6). When
/// files of other formats have model cards too, a model name is any card's, found as
/// [`Reading::card`] finds it: by case from a statement in Spectre mode, without from one in SPICE
/// mode, as each finds a card of its own file.
fn finish(cx: &mut Reading) {
    let Kept { models, spice_models, pending_spice } = std::mem::take(cx.state::<Kept>());
    let mixed = cx.foreign_cards("spectre");
    // the instances of the files of other formats are theirs to finish
    let others = cx.others("spectre");
    // The model cards of both languages, by lower case name, with the type of each: a `.model`
    // card of SPICE and a `model` statement of Spectre are the same to an instance of either
    // language, since a file may hold both (`simulator lang=`).
    let mut cards: HashMap<String, String> = spice_models;
    for (name, m) in &models {
        if let Some(ty) = family(&m.master).and_then(|f| family_type(f, &m.params)) {
            cards.entry(name.to_lowercase()).or_insert(ty);
        }
    }
    if mixed {
        // a name of another format's card tells nodes from a model name too
        for (_, _, plain) in &pending_spice {
            for t in plain.iter().filter(|t| cx.is_card(t)) {
                cards.entry(t.to_lowercase()).or_default();
            }
        }
    }
    for (lv, k, plain) in pending_spice {
        rnl_host_spice::resolve_nodes(&mut cx.doc.levels[lv].instances[k], &plain, &cards);
    }
    for lv in 0..cx.doc.levels.len() {
        for k in 0..cx.doc.levels[lv].instances.len() {
            let inst = &cx.doc.levels[lv].instances[k];
            if others.contains(&inst.file) {
                continue;
            }
            let loc = Loc::line(&inst.file, inst.line);
            if inst.letter.is_some() {
                // an element read in SPICE mode
                let letter = inst.letter;
                let mtype = match (&inst.model, inst.is_subckt || inst.mtype.is_some()) {
                    (Some(m), false) if mixed => {
                        let m = m.clone();
                        Some(cx.card(&m, false, loc).one().and_then(|c| c.mtype))
                    }
                    (Some(m), false) => Some(cards.get(&m.to_lowercase()).cloned()),
                    _ => None,
                };
                let inst = &mut cx.doc.levels[lv].instances[k];
                if let Some(mtype) = mtype {
                    inst.mtype = mtype;
                }
                // one that names no model card is the primitive of Spectre it equals, which the
                // rule package of Spectre, the only one of a Spectre file, draws
                if inst.model.is_none() {
                    inst.model = letter.and_then(spectre_master).map(String::from);
                }
                continue;
            }
            let master = inst.model.clone().unwrap_or_default();
            let primitive = PRIMITIVES.iter().find(|(m, _, _)| *m == master);
            let (terms, value_param, mtype, is_subckt) = if master == SWITCH {
                (Some((0..inst.nodes.len()).map(|k| format!("t{k}")).collect()), None, None, false)
            } else if let Some((_, t, v)) = primitive {
                // one without terminal names, a transmission line, has none to give
                let names = (!t.is_empty()).then(|| t.iter().map(|s| s.to_string()).collect::<Vec<_>>());
                (names, v.map(String::from), None, false)
            } else if mixed {
                match cx.card(&master, true, loc) {
                    Found::One(c) if c.format == "spectre" && models.contains_key(&c.name) => {
                        let m = &models[&c.name];
                        match family(&m.master) {
                            Some(f) => (family_terminals(f), family_value(f), family_type(f, &m.params), false),
                            None => (None, None, None, false),
                        }
                    }
                    Found::One(c) => match c.mtype {
                        Some(ty) => (type_terminals(&ty), type_value(&ty), Some(ty), false),
                        None => (None, None, None, false),
                    },
                    // the name of more than one card is none of them, and no subcircuit either
                    Found::NotUnique => (None, None, None, false),
                    // neither a primitive nor a model card: a subcircuit, of the netlist or not (6.4)
                    Found::Missing => (None, None, None, true),
                }
            } else if let Some(m) = models.get(&master) {
                match family(&m.master) {
                    Some(f) => (family_terminals(f), family_value(f), family_type(f, &m.params), false),
                    None => (None, None, None, false),
                }
            } else if let Some(ty) = cards.get(&master.to_lowercase()) {
                // a card of SPICE's, `.model pch_spice pmos`, named by an instance of Spectre's
                (type_terminals(ty), type_value(ty), Some(ty.clone()), false)
            } else {
                // neither a primitive nor a model card: a subcircuit, defined in the netlist or
                // elsewhere, such as a PDK device (6.4)
                (None, None, None, true)
            };
            let inst = &mut cx.doc.levels[lv].instances[k];
            inst.default_terminals = terms;
            inst.mtype = mtype;
            inst.is_subckt = is_subckt;
            let param =
                |inst: &Instance, name: &str| inst.params.iter().find(|(p, _)| p == name).map(|(_, v)| v.clone());
            if let Some(vp) = value_param {
                inst.value = param(inst, &vp);
            } else if master == "bsource" {
                // the value of a behavioural source is its voltage or its current
                inst.value = param(inst, "v").or_else(|| param(inst, "i"));
            }
        }
    }
}

/// The primitive of Spectre that an element of SPICE equals, by its letter, for the elements of a
/// SPICE part of a Spectre file that name no model card.
fn spectre_master(letter: char) -> Option<&'static str> {
    Some(match letter {
        'R' => "resistor",
        'C' => "capacitor",
        'L' => "inductor",
        'V' => "vsource",
        'I' => "isource",
        'E' => "vcvs",
        'G' => "vccs",
        'F' => "cccs",
        'H' => "ccvs",
        'B' => "bsource",
        'T' => "tline",
        _ => return None,
    })
}

/// The default terminal names of an instance of a model card of SPICE's, by the type of the card.
fn type_terminals(ty: &str) -> Option<Vec<String>> {
    let f = match ty {
        "nmos" | "pmos" => "mos",
        "npn" | "pnp" | "lpnp" => "bjt",
        "njf" | "pjf" => "jfet",
        "nmf" | "pmf" => "mesfet",
        "d" => "diode",
        "r" => "resistor",
        "c" => "capacitor",
        "l" => "inductor",
        "sw" => "relay",
        _ => return None,
    };
    family_terminals(f)
}

/// The parameter an instance of a model card of the type shows as its value.
fn type_value(ty: &str) -> Option<String> {
    matches!(ty, "r" | "c" | "l").then(|| ty.to_string())
}

/// The parameter an instance of a model card of the family shows as its value.
fn family_value(f: &str) -> Option<String> {
    match f {
        "resistor" => Some("r".into()),
        "capacitor" => Some("c".into()),
        "inductor" => Some("l".into()),
        _ => None,
    }
}

/// The language mode a file starts in (2.2), as its lines tell it ([`rnl_runtime::host::scan`]):
/// that of its first line that only one language reads, else Spectre for a `.scs` file and SPICE
/// for any other, as Spectre starts it. Each `simulator lang=` line switches the mode of the lines
/// after it, wherever it stands.
fn start_mode(path: &str, text: &str) -> Mode {
    match rnl_runtime::host::scan::scan(path, text).start {
        rnl_runtime::host::scan::Lang::Spectre => Mode::Spectre,
        rnl_runtime::host::scan::Lang::Spice => Mode::Spice,
    }
}

/// Follow the mode of a reading of `file` after its line `after` (`HostDocument::spice_mode`):
/// `spice` holds the line after which the run of lines read in SPICE mode began, while in one; a
/// run that a line ends, the switch to Spectre mode, goes into `regions` with that line.
fn spice_mode(spice: &mut Option<u32>, mode: Mode, after: u32, file: &str, regions: &mut Vec<(String, u32, u32)>) {
    match (mode, *spice) {
        (Mode::Spice, None) => *spice = Some(after),
        (Mode::Spectre, Some(from)) => {
            regions.push((file.to_string(), from, after));
            *spice = None;
        }
        _ => {}
    }
}

/// Read a Spectre document whose main file is `path`.
pub fn read(path: &str, provider: &dyn Provider, sink: &mut Sink) -> Option<HostDocument> {
    read_with_includes(path, provider, sink, &[])
}

/// Read additional files before resolving models, just like explicit root includes.
pub fn read_with_includes(
    path: &str,
    provider: &dyn Provider,
    sink: &mut Sink,
    includes: &[String],
) -> Option<HostDocument> {
    read_as(path, provider, sink, includes, true)
}

/// Index a library file without treating its first SPICE statement as a title.
pub fn read_library(path: &str, provider: &dyn Provider, sink: &mut Sink) -> Option<HostDocument> {
    read_as(path, provider, sink, &[], false)
}

/// Read every file of the netlist with the Spectre format.
fn read_as(
    path: &str,
    provider: &dyn Provider,
    sink: &mut Sink,
    includes: &[String],
    main_file: bool,
) -> Option<HostDocument> {
    let list: [&dyn Format; 1] = [&Spectre];
    let formats = Formats { list: &list, choose: &|_, _, _| (0, 0, true) };
    Reading::read(path, provider, sink, &formats, includes, main_file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rnl_runtime::source::MemoryProvider;

    /// A line without its comment, char by char: a `//` outside a string, at the start or after
    /// whitespace, begins it.
    fn scanned(s: &str) -> String {
        let chars: Vec<char> = s.chars().collect();
        let mut in_str = false;
        for k in 0..chars.len() {
            if chars[k] == '"' {
                in_str = !in_str;
            }
            if !in_str && chars[k] == '/' && chars.get(k + 1) == Some(&'/') && (k == 0 || chars[k - 1].is_whitespace())
            {
                return chars[..k].iter().collect::<String>().trim().to_string();
            }
        }
        s.trim().to_string()
    }

    #[test]
    fn a_line_without_a_comment_marker_is_only_trimmed() {
        for line in [
            "",
            "  R1 (a b) resistor r=1k  ",
            "R1 (a b) resistor r=1k // load",
            "// all a comment",
            "x \"a // b\" c // d",
            "path=a//b",
            "C1 (a b) capacitor\u{3000}// wide space",
            "réglage é=1 // é",
            "section tt",
        ] {
            assert_eq!(strip_comment(line), scanned(line), "{line:?}");
        }
    }

    #[test]
    fn instances_models_and_subckts() {
        let net = "// title\nsimulator lang=spectre\nglobal 0 vdd!\nmodel nch bsim4 type=n\nmodel pch bsim4 type=p\nsubckt inv (a y vdd vss)\n  MP (y a vdd vdd) pch w=2u\n  MN (y a vss vss) nch w=1u\n// @RNL {#MN @PLACE(0, 0)}\nends inv\nX1 (in out vdd! 0) inv\nR1 (out 0) resistor r=1k\nV1 vdd! 0 vsource dc=1.8\nD\\<3\\> (a b) diode\ntran1 tran stop=1n\nC1 (out 0) capacitor \\\n  c=1p\n// @RNL {\n//   #R1 @PLACE(1, 2)\n// }\n";
        let p = MemoryProvider::new().with("a.scs", net);
        let mut sink = Sink::new();
        let doc = read("a.scs", &p, &mut sink).unwrap();
        assert!(sink.all().is_empty(), "{:?}", sink.all());
        let main = doc.main();
        let names: Vec<&str> = main.instances.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["X1", "R1", "V1", "D<3>", "C1"]);
        assert!(main.instances[0].is_subckt);
        assert_eq!(main.instances[1].value.as_deref(), Some("1k"));
        assert_eq!(main.instances[1].default_terminals, Some(vec!["p".into(), "n".into()]));
        assert_eq!(main.instances[2].nodes, vec!["vdd!", "0"]);
        assert_eq!(main.instances[4].value.as_deref(), Some("1p"));
        assert_eq!(main.records.len(), 1);
        let inv = &doc.levels[1];
        assert_eq!(inv.ports, vec!["a", "y", "vdd", "vss"]);
        assert_eq!(inv.instances[0].mtype.as_deref(), Some("pmos"));
        assert_eq!(inv.instances[1].default_terminals.as_ref().unwrap()[0], "d");
        assert_eq!(inv.records.len(), 1);
        assert!(doc.globals.contains("vdd!"));
    }

    #[test]
    fn switches_relays_and_transformers() {
        // a switch has a terminal for each node, t0 its common one; a relay is S of SPICE, as a
        // primitive or a model card of type sw; a transformer has two windings, named as the
        // language names those of T and O (6.12)
        let net = "// t\nsimulator lang=spectre\nmodel rl relay ropen=1G\nS1 (a b) switch\n\
                   S2 (a b c d) switch position=2\nK1 (a b c d) relay\nK2 (a b c d) rl\n\
                   T1 (a b c d) transformer n1=1 n2=2\n";
        let p = MemoryProvider::new().with("a.scs", net);
        let mut sink = Sink::new();
        let doc = read("a.scs", &p, &mut sink).unwrap();
        assert!(sink.all().is_empty(), "{:?}", sink.all());
        let seen: Vec<(Vec<String>, Option<&str>)> =
            doc.main().instances.iter().map(|i| (i.default_terminals.clone().unwrap(), i.mtype.as_deref())).collect();
        let t = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            seen,
            [
                (t(&["t0", "t1"]), None),
                (t(&["t0", "t1", "t2", "t3"]), None),
                (t(&["p", "n", "cp", "cn"]), None),
                (t(&["p", "n", "cp", "cn"]), Some("sw")),
                (t(&["p1", "n1", "p2", "n2"]), None),
            ]
        );
        assert!(doc.main().instances.iter().all(|i| !i.is_subckt));
    }

    #[test]
    fn an_instance_named_as_a_directive_in_another_case() {
        // Spectre is case-sensitive, so `IF` and `Real` are instances, not `if` and `real`.
        let net = "// t\nsimulator lang=spectre\nIF (a 0) isource dc=1m\nReal (a 0) resistor r=1k\n";
        let p = MemoryProvider::new().with("a.scs", net);
        let mut sink = Sink::new();
        let doc = read("a.scs", &p, &mut sink).unwrap();
        assert!(sink.all().is_empty(), "{:?}", sink.all());
        let names: Vec<&str> = doc.main().instances.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["IF", "Real"]);
    }

    #[test]
    fn a_keyword_in_another_case_names_an_instance() {
        // Spectre mode is case-sensitive and its keywords are lowercase: `Subckt`, `Ends`, `Model`,
        // `Include`, `Parameters` and the like name instances, in a subcircuit as at the top
        let net = "// t\nsimulator lang=spectre\nsubckt cell a b\nInline (a b) resistor r=1\nEnds (a b) resistor r=2\n\
                   ends cell\nSubckt (a 0) resistor r=1\nModel (a 0) resistor r=1\nInclude (a 0) resistor r=1\n\
                   Parameters (a 0) resistor r=1\nGlobal (a 0) resistor r=1\nSimulator (a 0) resistor r=1\n\
                   X1 (a 0) cell\n";
        let p = MemoryProvider::new().with("a.scs", net);
        let mut sink = Sink::new();
        let doc = read("a.scs", &p, &mut sink).unwrap();
        assert!(sink.all().is_empty(), "{:?}", sink.all());
        let names: Vec<&str> = doc.main().instances.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["Subckt", "Model", "Include", "Parameters", "Global", "Simulator", "X1"]);
        let cell = doc.levels.iter().find(|l| l.name == "cell").expect("the subcircuit cell");
        let names: Vec<&str> = cell.instances.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["Inline", "Ends"]);
    }

    #[test]
    fn insensitive_spectre_mode_reads_keywords_in_any_case() {
        // `simulator lang=spectre insensitive=yes`: the keywords are read in any case
        let net = "// t\nsimulator lang=spectre insensitive=yes\nSUBCKT cell a b\nPARAMETERS w=1\n\
                   R1 (a b) resistor r=1\nENDS cell\nX1 (n 0) cell\nIF (n 0) isource dc=1m\n";
        let p = MemoryProvider::new().with("a.scs", net);
        let mut sink = Sink::new();
        let doc = read("a.scs", &p, &mut sink).unwrap();
        assert!(sink.all().is_empty(), "{:?}", sink.all());
        let names: Vec<&str> = doc.main().instances.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["X1"], "IF opens a conditional, as `if` does");
        let cell = doc.levels.iter().find(|l| l.name == "cell").expect("the subcircuit cell");
        assert_eq!(cell.instances.len(), 1);
        assert!(cell.params.iter().any(|(k, _)| k == "w"), "{:?}", cell.params);
    }

    #[test]
    fn insensitive_spectre_mode_compares_names_without_case() {
        // after `insensitive=yes`, as Spectre reads it (3.6): `n` and `N` are one net, the instance
        // finds `CELL` as `cell`, and the subcircuit read there compares its names without case
        let net = "// t\nsimulator lang=spectre insensitive=yes\nsubckt cell A B\nR1 (a b) resistor r=1\nends cell\n\
                   X1 (n 0) CELL\nR2 (N 0) resistor r=1\n";
        let p = MemoryProvider::new().with("a.scs", net);
        let mut sink = Sink::new();
        let doc = read("a.scs", &p, &mut sink).unwrap();
        assert!(sink.all().is_empty(), "{:?}", sink.all());
        let top = doc.main();
        assert!(top.ignores_case && !top.case_sensitive);
        let x1 = top.instances.iter().find(|i| i.name == "X1").unwrap();
        let cell = doc.subckt_of(x1).expect("X1 finds cell");
        assert_eq!(doc.levels[cell].name, "cell");
        assert!(doc.levels[cell].ignores_case);
        assert_eq!(doc.key_in(0, "N"), doc.key_in(0, "n"));
        assert_eq!(doc.key_in(cell, "A"), doc.key_in(cell, "a"));
        assert_eq!(top.inst("x1"), top.inst("X1"));
        // without it, Spectre compares names by case
        let net = "// t\nsimulator lang=spectre\nsubckt cell A B\nR1 (A B) resistor r=1\nends cell\nX1 (n 0) CELL\n";
        let p = MemoryProvider::new().with("a.scs", net);
        let mut sink = Sink::new();
        let doc = read("a.scs", &p, &mut sink).unwrap();
        let x1 = doc.main().instances.iter().find(|i| i.name == "X1").unwrap();
        assert_eq!(doc.subckt_of(x1), None);
        assert_ne!(doc.key_in(0, "N"), doc.key_in(0, "n"));
    }

    #[test]
    fn an_instance_named_endsection_does_not_end_the_section() {
        let net = "// t\nsimulator lang=spectre\ninclude \"lib.scs\" section=tt\n";
        let lib = "simulator lang=spectre\nlibrary models\nsection tt\nEndsection (a 0) resistor r=1\n\
                   R2 (a 0) resistor r=2\nendsection tt\nendlibrary\n";
        let p = MemoryProvider::new().with("a.scs", net).with("lib.scs", lib);
        let mut sink = Sink::new();
        let doc = read("a.scs", &p, &mut sink).unwrap();
        assert!(sink.all().is_empty(), "{:?}", sink.all());
        // the instances of a section are the including circuit's; R2 is read, so the section goes on
        let names: Vec<&str> = doc.main().instances.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["Endsection", "R2"]);
    }

    #[test]
    fn a_section_name_in_quotes_selects_the_section() {
        // `include "lib.scs" section="tt"`, as model libraries are often included: the quotes are
        // not part of the name
        let net = "// t\nsimulator lang=spectre\ninclude \"lib.scs\" section=\"tt\"\n";
        let lib = "simulator lang=spectre\nlibrary models\nsection ff\nR1 (a 0) resistor r=1\nendsection ff\n\
                   section tt\nR2 (a 0) resistor r=2\nendsection tt\nendlibrary\n";
        let p = MemoryProvider::new().with("a.scs", net).with("lib.scs", lib);
        let mut sink = Sink::new();
        let doc = read("a.scs", &p, &mut sink).unwrap();
        assert!(sink.all().is_empty(), "{:?}", sink.all());
        let names: Vec<&str> = doc.main().instances.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["R2"]);
        assert_eq!(doc.levels[1].section.as_deref(), Some("tt"));
    }

    /// Files in memory, with the number of times each is read.
    struct Counting(MemoryProvider, std::cell::RefCell<std::collections::BTreeMap<String, usize>>);

    impl Provider for Counting {
        fn read(&self, path: &str) -> Option<String> {
            *self.1.borrow_mut().entry(path.to_string()).or_default() += 1;
            self.0.read(path)
        }
    }

    #[test]
    fn a_file_is_read_once_for_each_include_of_it() {
        // two sections of one library: the library is read once for each include, the main file
        // once
        let net = "// t\nsimulator lang=spectre\ninclude \"lib.scs\" section=ff\ninclude \"lib.scs\" section=tt\n";
        let lib = "simulator lang=spectre\nlibrary models\nsection ff\nR1 (a 0) resistor r=1\nendsection ff\n\
                   section tt\nR2 (a 0) resistor r=2\nendsection tt\nendlibrary\n";
        let p = Counting(MemoryProvider::new().with("a.scs", net).with("lib.scs", lib), Default::default());
        let mut sink = Sink::new();
        let doc = read("a.scs", &p, &mut sink).unwrap();
        assert!(sink.all().is_empty(), "{:?}", sink.all());
        let names: Vec<&str> = doc.main().instances.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["R1", "R2"]);
        let reads: Vec<(String, usize)> = p.1.into_inner().into_iter().collect();
        assert_eq!(reads, [("a.scs".to_string(), 1), ("lib.scs".to_string(), 2)]);
    }

    #[test]
    fn spice_mode_and_sections() {
        let net = "// t\nsimulator lang=spectre\ninclude \"lib.scs\" section=tt\nsimulator lang=spice\nR1 a 0 1k\n* @RNL {#R1 @PLACE(0, 0)}\nsimulator lang=spectre\nR2 (a 0) resistor r=2k\n";
        let lib = "simulator lang=spectre\nlibrary models\nsection ff\n// @RNL {#X}\nmodel nch bsim4 type=n\nendsection ff\nsection tt\nmodel nch bsim4 type=n\nendsection tt\nendlibrary\n";
        let p = MemoryProvider::new().with("a.scs", net).with("lib.scs", lib);
        let mut sink = Sink::new();
        let doc = read("a.scs", &p, &mut sink).unwrap();
        assert_eq!(sink.all().len(), 1, "{:?}", sink.all());
        let names: Vec<&str> = doc.main().instances.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["R1", "R2"]);
        assert_eq!(doc.main().instances[0].value.as_deref(), Some("1k"));
        assert_eq!(doc.main().records.len(), 1);
        assert_eq!(doc.levels[1].name, "lib.scs (tt)");
        assert_eq!(doc.levels[1].section.as_deref(), Some("tt"));
    }

    #[test]
    fn protected_regions() {
        // Spectre's protect … unprotect, and .prot … .unprot in SPICE mode: read, a record in them
        // with a warning (2.2)
        let net = "// t\nprotect\nsubckt cell (a b)\nR1 (a b) resistor r=1k\n// @RNL {#R1 @PLACE(0, 0)}\nends cell\n\
                   unprotect\nsimulator lang=spice\n.prot\nX1 n1 n2 cell\n* @RNL {#X1 @PLACE(5, 0)}\n.unprot\n";
        let p = MemoryProvider::new().with("a.scs", net);
        let mut sink = Sink::new();
        let doc = read("a.scs", &p, &mut sink).unwrap();
        assert_eq!((doc.levels[1].records.len(), doc.main().records.len(), doc.main().instances.len()), (1, 1, 1));
        let said: Vec<(&str, Option<Loc>)> = sink.all().iter().map(|d| (d.message.as_str(), d.loc.clone())).collect();
        assert_eq!(said, [(PROTECTED, Some(Loc::line("a.scs", 5))), (PROTECTED_SPICE, Some(Loc::line("a.scs", 11)))]);
        assert_eq!(doc.protected, [("a.scs".to_string(), 2, 7), ("a.scs".to_string(), 9, 12)]);
    }

    #[test]
    fn the_lines_read_in_spice_mode() {
        // where `//` is no comment (2.2): from a `simulator lang=spice` to the `simulator
        // lang=spectre` after it, or to the end of the file; from the start of a file whose lines
        // start it in SPICE mode, such as m.scs, whose first deciding line is SPICE's `.lib`
        let net = "// t\nsimulator lang=spice\nR1 a 0 1k\nsimulator lang=spectre\ninclude \"x.inc\"\n\
                   simulator lang=spice\n.lib \"m.scs\" tt\nR2 a 0 1k\n";
        let inc = "* x\nsimulator lang=spectre\nR3 (a 0) resistor r=1k\n";
        let lib = "* m\n.lib tt\n.model nch nmos\n.endl tt\n";
        let p = MemoryProvider::new().with("a.scs", net).with("x.inc", inc).with("m.scs", lib);
        let mut sink = Sink::new();
        let doc = read("a.scs", &p, &mut sink).unwrap();
        // the circuit of the main file holds what its included file writes
        let names: Vec<&str> = doc.main().instances.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["R1", "R3", "R2"]);
        let region = |f: &str, a, b| (f.to_string(), a, b);
        assert_eq!(
            doc.spice_mode,
            [region("a.scs", 2, 4), region("x.inc", 0, 2), region("m.scs", 0, 5), region("a.scs", 6, 9)]
        );
        // the switches themselves: each is read in the mode before it
        let spice: Vec<u32> = (1..=9).filter(|&l| doc.in_spice_mode("a.scs", l)).collect();
        assert_eq!(spice, [3, 4, 7, 8, 9]);
    }

    #[test]
    fn the_ports_of_a_subckt_read_in_spice_mode_on_its_continuation_lines() {
        // as the SPICE adapter reads them: the `+` lines of a `.subckt` add ports, up to its
        // parameters, and an end-of-line comment holds none
        for (text, ports) in [
            (".subckt cell a\n+ b\nR1 a b 1k\n.ends cell\n", vec!["a", "b"]),
            (".subckt cell a b ; two ports\nR1 a b 1k\n.ends cell\n", vec!["a", "b"]),
            (".subckt cell a\n+ b params: w=1\n+ c=2\n.ends cell\n", vec!["a", "b"]),
        ] {
            let p = MemoryProvider::new().with("t.scs", &format!("// t\nsimulator lang=spice\n{text}"));
            let mut sink = Sink::new();
            let doc = read("t.scs", &p, &mut sink).unwrap();
            assert!(sink.all().is_empty(), "{text}: {:?}", sink.all());
            assert_eq!(doc.levels[1].ports, ports, "{text}");
        }
    }

    #[test]
    fn a_scs_file_reads_its_first_line_as_a_statement() {
        // a file that starts in Spectre mode has no title line, as Spectre reads it (2.2): a
        // subcircuit written on line 1 is built, with its ports, and nothing is said of it
        let net = "subckt inv (a y)\nR1 (a y) resistor r=1k\nends inv\nX1 (p q) inv\n";
        let p = MemoryProvider::new().with("t.scs", net);
        let mut sink = Sink::new();
        let doc = read("t.scs", &p, &mut sink).unwrap();
        assert!(sink.all().is_empty(), "{:?}", sink.all());
        let inv = doc.levels.iter().find(|l| l.name == "inv").expect("the subcircuit on line 1");
        assert_eq!(inv.ports, ["a", "y"]);
        assert_eq!(inv.instances.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["R1"]);
        assert_eq!(doc.main().instances.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["X1"]);
    }

    #[test]
    fn a_comment_on_the_first_line_of_a_scs_file_is_a_comment() {
        let net = "// an inverter\nR1 (a 0) resistor r=1k\n";
        let p = MemoryProvider::new().with("t.scs", net);
        let mut sink = Sink::new();
        let doc = read("t.scs", &p, &mut sink).unwrap();
        assert!(sink.all().is_empty(), "{:?}", sink.all());
        assert_eq!(doc.main().instances.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["R1"]);
    }

    #[test]
    fn rnl_on_the_first_line_of_a_scs_file_is_not_read() {
        // the first line of any file never carries RNL, a file that starts in Spectre mode too
        let net = "// @RNL {#R1 @PLACE(0, 0)}\nR1 (a 0) resistor r=1k\n// @RNL {#R1 @PLACE(1, 2)}\n";
        let p = MemoryProvider::new().with("t.scs", net);
        let mut sink = Sink::new();
        let doc = read("t.scs", &p, &mut sink).unwrap();
        assert_eq!(doc.main().records.iter().map(|r| r.lines.0).collect::<Vec<u32>>(), [3]);
        let first: Vec<_> = sink.all().iter().filter(|d| d.code == codes::HOST_RNL_ON_FIRST_LINE).collect();
        assert_eq!(first.len(), 1, "{:?}", sink.all());
        assert_eq!(first[0].loc.as_ref().map(|l| l.line), Some(1));
    }

    #[test]
    fn first_line_rnl_is_reported_once_and_the_spectre_statement_is_read() {
        for (first, instances) in
            [("  // @RNL {#R1 @PLACE(0, 0)}", 0), ("R1 (a 0) resistor r=1k // @RNL {#R1 @PLACE(0, 0)}", 1)]
        {
            let files = MemoryProvider::new().with("t.scs", first);
            let mut sink = Sink::new();
            let doc = read("t.scs", &files, &mut sink).unwrap();
            assert_eq!(doc.main().instances.len(), instances);
            let codes: Vec<_> = sink.all().iter().map(|d| d.code).collect();
            assert_eq!(codes, [codes::HOST_RNL_ON_FIRST_LINE]);
        }
    }

    #[test]
    fn indented_protection_pragma_on_line_one_opens_one_region() {
        let net = "  // pragma protect begin_protected\nR0 (a 0) resistor r=1k\n\
                   // pragma protect end_protected\nR1 (a 0) resistor r=1k\n";
        let files = MemoryProvider::new().with("t.scs", net);
        let mut sink = Sink::new();
        let doc = read("t.scs", &files, &mut sink).unwrap();
        assert!(sink.all().is_empty(), "{:?}", sink.all());
        assert_eq!(doc.main().instances.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["R1"]);
    }

    #[test]
    fn a_file_that_starts_in_spice_mode_keeps_its_first_line_as_its_title() {
        // also when it switches to Spectre mode later: the mode it starts in decides (2.2)
        let net = "R0 a 0 1k\nR1 a 0 1k\nsimulator lang=spectre\nR2 (a 0) resistor r=1k\n";
        let p = MemoryProvider::new().with("t.sp", net);
        let mut sink = Sink::new();
        let doc = read("t.sp", &p, &mut sink).unwrap();
        assert_eq!(doc.main().instances.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["R1", "R2"]);
    }

    #[test]
    fn a_file_that_starts_in_spice_mode_is_in_it_up_to_its_switch() {
        // a file whose first line that only one language reads is SPICE's starts in SPICE mode:
        // before `simulator lang=spectre`, `//` is no comment and carries no record; after it, it
        // does (2.2). So for the main file and an included one
        let net = "title\nR0 a 0 1k\n// @RNL {#R1 @PLACE(0, 0)}\nsimulator lang=spectre\ninclude \"x.inc\"\n\
                   R1 (a 0) resistor r=1k\n// @RNL {#R1 @PLACE(1, 2)}\n";
        let inc =
            "* x\nR9 b 0 1k\n// @RNL {#R2 @PLACE(0, 0)}\nsimulator lang=spectre\nR2 (a 0) resistor r=1k\n// @RNL {#R2 @PLACE(3, 4)}\n";
        let p = MemoryProvider::new().with("t.net", net).with("x.inc", inc);
        let mut sink = Sink::new();
        let doc = read("t.net", &p, &mut sink).unwrap();
        let lines = |lv: usize| doc.levels[lv].records.iter().map(|r| r.lines.0).collect::<Vec<u32>>();
        assert_eq!((lines(0), lines(1)), (vec![7], vec![6]));
        // the lines with `//` in SPICE mode are statements of the host, which the adapter skips
        let said: Vec<(String, u32)> =
            sink.all().iter().filter_map(|d| d.loc.as_ref().map(|l| (l.file.clone(), l.line))).collect();
        assert!(said.contains(&("t.net".into(), 3)) && said.contains(&("x.inc".into(), 3)), "{:?}", sink.all());
    }

    #[test]
    fn a_file_whose_first_deciding_line_is_spectres_starts_in_spectre_mode() {
        // whatever its suffix: its `//` lines are comments from line 2 on, and its line 1 is no title
        let net = "* t\n// @RNL {#R1 @PLACE(0, 0)}\nR1 (a 0) resistor r=1k\n";
        let p = MemoryProvider::new().with("t.net", net);
        let mut sink = Sink::new();
        let doc = read("t.net", &p, &mut sink).unwrap();
        assert_eq!(doc.main().records.iter().map(|r| r.lines.0).collect::<Vec<u32>>(), [2]);
        assert!(doc.spice_mode.is_empty(), "{:?}", doc.spice_mode);
        assert!(sink.all().is_empty(), "{:?}", sink.all());
    }

    #[test]
    fn names_defined_twice() {
        // names compare by case in SPICE mode too, and each subcircuit has names of its own
        let net = "// t\nsimulator lang=spectre\nR1 (a 0) resistor r=1k\nr1 (a 0) resistor r=1k\nsimulator lang=spice\nR1 a 0 2k\nsimulator lang=spectre\nsubckt cell (a)\nR1 (a 0) resistor r=1k\nends cell\n";
        let p = MemoryProvider::new().with("a.scs", net);
        let mut sink = Sink::new();
        let doc = read("a.scs", &p, &mut sink).unwrap();
        let msgs: Vec<&str> = sink.all().iter().map(|d| d.message.as_str()).collect();
        assert_eq!(msgs, vec!["instance R1 is defined twice"]);
        let names: Vec<&str> = doc.main().instances.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, vec!["R1", "r1"]);
        assert_eq!(doc.main().instances[1].order, 1);
        assert_eq!(doc.levels[1].instances.len(), 1);
    }

    #[test]
    fn files_are_named_relative_to_the_main_file_at_the_root_too() {
        // a file beside the main file and one below it, each with RNL in a library section not selected
        let top = "// top\nsimulator lang=spectre\ninclude \"x.scs\" section=tt\ninclude \"sub/y.scs\" section=tt\n";
        let lib = "library models\nsection ff\n// @RNL {#X}\nendsection ff\nsection tt\nendsection tt\nendlibrary\n";
        for dir in ["", "/w"] {
            let p = MemoryProvider::new()
                .with(&format!("{dir}/top.scs"), top)
                .with(&format!("{dir}/x.scs"), lib)
                .with(&format!("{dir}/sub/y.scs"), lib);
            let mut sink = Sink::new();
            let doc = read(&format!("{dir}/top.scs"), &p, &mut sink).unwrap();
            let sources: Vec<&str> = doc.sources.iter().map(|(f, _)| f.as_str()).collect();
            assert_eq!(sources, ["top.scs", "x.scs", "sub/y.scs"], "{dir}");
            let files: Vec<&str> = doc.levels.iter().map(|l| l.file.as_str()).collect();
            assert_eq!(files, ["top.scs", "x.scs", "sub/y.scs"], "{dir}");
            let places: Vec<Option<Loc>> = sink.all().iter().map(|d| d.loc.clone()).collect();
            assert_eq!(places, [Some(Loc::line("x.scs", 3)), Some(Loc::line("sub/y.scs", 3))], "{dir}");
        }
    }

    #[test]
    fn included_files_of_one_name_in_two_directories_are_two_sources() {
        // a/x.scs and b/x.scs: each is a source, by its name relative to the main file, with its text
        let top =
            "// top\nsimulator lang=spectre\ninclude \"a/x.scs\"\ninclude \"b/x.scs\"\nX1 (n1 0) ca\nX2 (n2 0) cb\n";
        let a = "// a\nsubckt ca (p n)\nR1 (p n) resistor r=1k\nends ca\n";
        let b = "// b\nsubckt cb (p n)\nR1 (p n) resistor r=2k\nends cb\n";
        let p = MemoryProvider::new().with("/w/top.scs", top).with("/w/a/x.scs", a).with("/w/b/x.scs", b);
        let mut sink = Sink::new();
        let doc = read("/w/top.scs", &p, &mut sink).unwrap();
        assert!(sink.all().is_empty(), "{:?}", sink.all());
        let sources: Vec<(&str, &str)> = doc.sources.iter().map(|(f, t)| (f.as_str(), t.as_str())).collect();
        assert_eq!(sources, [("top.scs", top), ("a/x.scs", a), ("b/x.scs", b)]);
    }

    fn read_one(net: &str) -> HostDocument {
        let p = MemoryProvider::new().with("a.scs", net);
        let mut sink = Sink::new();
        let doc = read("a.scs", &p, &mut sink).unwrap();
        assert!(sink.all().is_empty(), "{:?}", sink.all());
        doc
    }

    fn named<'a>(doc: &'a HostDocument, name: &str) -> &'a Instance {
        doc.main().instances.iter().find(|i| i.name == name).unwrap_or_else(|| panic!("no {name}"))
    }

    fn words(n: &[&str]) -> Vec<String> {
        n.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_words_of_a_statement() {
        // `name = value`, `name= value` and `name =value` are `name=value`; a value in parentheses
        // or brackets after an `=` is whole, with the spaces it holds; the parentheses of a node
        // list stay tokens of their own
        let t = tokens;
        assert_eq!(t("model pch bsim4 type = p"), ["model", "pch", "bsim4", "type=p"]);
        assert_eq!(t("m (a b) nch w= 1u l =100n"), ["m", "(", "a", "b", ")", "nch", "w=1u", "l=100n"]);
        assert_eq!(
            t("R1 (a b) resistor r=(1k + 2k) tc1=0"),
            ["R1", "(", "a", "b", ")", "resistor", "r=(1k + 2k)", "tc1=0"]
        );
        assert_eq!(t("R1 (a b) resistor r = (1k+(2k*3))"), ["R1", "(", "a", "b", ")", "resistor", "r=(1k+(2k*3))"]);
        assert_eq!(
            t("S1 (a b) switch table=[1 2 3] x=1"),
            ["S1", "(", "a", "b", ")", "switch", "table=[1 2 3]", "x=1"]
        );
        assert_eq!(t("B1 (a b) bsource v=\"2 * v(a)\""), ["B1", "(", "a", "b", ")", "bsource", "v=\"2 * v(a)\""]);
    }

    #[test]
    fn the_type_of_a_model_card_written_with_spaces_around_its_equals_sign() {
        let doc = read_one(
            "// t\nsimulator lang=spectre\nmodel pch_spaced bsim4 type = p\nmodel pch_after bsim4 type= p\n\
             model pch_before bsim4 type =p\nMP1 (d g s b) pch_spaced w=1u\nMP2 (d g s b) pch_after\nMP3 (d g s b) pch_before\n",
        );
        for n in ["MP1", "MP2", "MP3"] {
            assert_eq!(named(&doc, n).mtype.as_deref(), Some("pmos"), "{n}");
        }
    }

    #[test]
    fn a_binned_model_is_known_by_its_full_name_and_by_its_base_name() {
        let doc = read_one(
            "// t\nsimulator lang=spectre\nmodel pch_bin.1 bsim4 type=p\nmodel nch_bin.2 bsim4 type=n\n\
             MP_base (d g s b) pch_bin w=1u\nMP_full (d g s b) pch_bin.1 w=1u\nMN_base (d g s b) nch_bin\nMN_full (d g s b) nch_bin.2\n",
        );
        let seen: Vec<(Option<&str>, bool)> = ["MP_base", "MP_full", "MN_base", "MN_full"]
            .iter()
            .map(|n| (named(&doc, n).mtype.as_deref(), named(&doc, n).is_subckt))
            .collect();
        assert_eq!(seen, [(Some("pmos"), false), (Some("pmos"), false), (Some("nmos"), false), (Some("nmos"), false)]);
        assert_eq!(named(&doc, "MP_full").default_terminals, Some(words(&["d", "g", "s", "b"])));
    }

    #[test]
    fn the_model_families_that_are_no_subcircuit() {
        // utsoi, hisim_hv, dio500 and the MESFETs are models of a family, as the others are
        let doc = read_one(
            "// t\nsimulator lang=spectre\nmodel n_utsoi utsoi type=n\nmodel p_hisim hisim_hv type=p\nmodel d_500 dio500\n\
             model z_gaas gaas type=n\nmodel z_ang angelov type=p\nmodel j_n jfet type=n\n\
             M_utsoi (d g s b) n_utsoi\nM_hisim (d g s b) p_hisim\nD_jun (a c) d_500\nZ_mes (d g s) z_gaas\nZ_ang (d g s) z_ang\nJ1 (d g s) j_n\n",
        );
        let seen: Vec<(Option<&str>, Option<Vec<String>>)> = ["M_utsoi", "M_hisim", "D_jun", "Z_mes", "Z_ang", "J1"]
            .iter()
            .map(|n| (named(&doc, n).mtype.as_deref(), named(&doc, n).default_terminals.clone()))
            .collect();
        let mos = Some(words(&["d", "g", "s", "b"]));
        let fet = Some(words(&["d", "g", "s"]));
        assert_eq!(
            seen,
            [
                (Some("nmos"), mos.clone()),
                (Some("pmos"), mos),
                (Some("d"), Some(words(&["a", "k"]))),
                (Some("nmf"), fet.clone()),
                (Some("pmf"), fet.clone()),
                (Some("njf"), fet),
            ]
        );
        assert!(doc.main().instances.iter().all(|i| !i.is_subckt));
    }

    #[test]
    fn a_coupling_of_inductors_is_no_instance_and_a_tline_is_one() {
        let doc = read_one(
            "// t\nsimulator lang=spectre\nL1 (p1 n1) inductor l=1n\nL2 (p2 n2) inductor l=2n\n\
             K1 mutual_inductor ind1=L1 ind2=L2 coupling=0.99\nTL1 (in_p in_n out_p out_n) tline z0=50 td=500p\n",
        );
        let names: Vec<&str> = doc.main().instances.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["L1", "L2", "TL1"]);
        let tl = named(&doc, "TL1");
        assert_eq!((tl.is_subckt, tl.model.as_deref(), tl.value.as_deref()), (false, Some("tline"), Some("50")));
        assert_eq!((tl.nodes.len(), tl.default_terminals.clone()), (4, Some(words(&["p1", "n1", "p2", "n2"]))));
    }

    #[test]
    fn the_value_of_a_passive_of_a_model_card_a_source_and_an_expression() {
        let doc = read_one(
            "// t\nsimulator lang=spectre\nmodel rpoly resistor rsh=500\nmodel cmim capacitor\nmodel lind inductor\n\
             R_mod (a1 b1) rpoly r=2k\nC_mod (a2 b2) cmim c=1p\nL_mod (a7 b7) lind l=3n\n\
             B_v (a3 b3) bsource v=2*v(a1)\nB_i (a8 b8) bsource i = v(a1)/1k\n\
             R_expr (a4 b4) resistor r=(1k+2k)\nR_milli (a5 b5) resistor r=10m\nR_mega (a6 b6) resistor r=10M\n",
        );
        let value = |n: &str| named(&doc, n).value.clone().unwrap_or_default();
        assert_eq!(
            ["R_mod", "C_mod", "L_mod", "B_v", "B_i", "R_expr", "R_milli", "R_mega"].map(value),
            ["2k", "1p", "3n", "2*v(a1)", "v(a1)/1k", "(1k+2k)", "10m", "10M"]
        );
        // the model card gives the type of a passive, and its terminal names
        assert_eq!(named(&doc, "R_mod").mtype.as_deref(), Some("r"));
        assert_eq!(named(&doc, "C_mod").default_terminals, Some(words(&["p", "n"])));
    }

    #[test]
    fn the_two_languages_share_their_model_cards_and_name_their_elements_alike() {
        // a SPICE element in a .scs file is drawn by the rule package of Spectre, so it gets the
        // master of Spectre it equals; a card of one language names the instance of the other
        let doc = read_one(
            "// t\nsimulator lang=spectre\nmodel pch_scs bsim4 type=p\nsimulator lang=spice\n.model pch_sp pmos level=54\n\
             R_sp a b 10k\nC_sp b ref 1p\nMP_sp_scs d1 g1 s1 b1 pch_scs w=1u\nMP_sp_sp d2 g2 s2 b2 pch_sp w=1u\n\
             simulator lang=spectre\nMP_scs_sp (d3 g3 s3 b3) pch_sp w=1u\nQ_scs (c b e) npn_sp\n",
        );
        let (r, c) = (named(&doc, "R_sp"), named(&doc, "C_sp"));
        assert_eq!((r.model.as_deref(), r.value.as_deref()), (Some("resistor"), Some("10k")));
        assert_eq!((c.model.as_deref(), c.value.as_deref()), (Some("capacitor"), Some("1p")));
        for n in ["MP_sp_scs", "MP_sp_sp", "MP_scs_sp"] {
            let i = named(&doc, n);
            assert_eq!((i.mtype.as_deref(), i.is_subckt), (Some("pmos"), false), "{n}");
        }
        assert_eq!(named(&doc, "MP_scs_sp").default_terminals, Some(words(&["d", "g", "s", "b"])));
        // a model that no card names is still a subcircuit of the file's own
        assert!(named(&doc, "Q_scs").is_subckt);
    }

    #[test]
    fn a_subcircuit_named_like_an_analysis_in_another_case_has_instances() {
        // Spectre mode reads `ac` as an analysis in that case only: `AC` names a subcircuit, as `IF`
        // names an instance; with `insensitive=yes` the analysis is read in any case
        let doc = read_one(
            "// t\nsimulator lang=spectre\nsubckt AC (p n)\nR1 (p n) resistor r=1k\nends AC\nX1 (a b) AC\nac1 ac start=1 stop=1G\n",
        );
        assert_eq!(named(&doc, "X1").model.as_deref(), Some("AC"));
        assert!(named(&doc, "X1").is_subckt);
        assert!(doc.main().instances.iter().all(|i| i.name != "ac1"));
        let doc = read_one("// t\nsimulator lang=spectre insensitive=yes\nX1 (a b) AC\n");
        assert!(doc.main().instances.is_empty());
    }

    #[test]
    fn an_include_with_spaces_in_its_name_in_spice_mode() {
        let net = "// t\nsimulator lang=spice\n.include \"two words.inc\"\nsimulator lang=spectre\nX1 (a) cell\n";
        let p = MemoryProvider::new().with("a.scs", net).with("two words.inc", "* inc\n.subckt cell a\n.ends\n");
        let mut sink = Sink::new();
        let doc = read("a.scs", &p, &mut sink).unwrap();
        assert!(sink.all().is_empty(), "{:?}", sink.all());
        assert!(doc.subckt("cell").is_some());
    }
}
