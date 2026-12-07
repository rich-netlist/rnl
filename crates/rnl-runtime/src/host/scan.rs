//! The language a netlist file is written in, SPICE or Spectre, told from its lines when no format is
//! set for it: the rule of the tools, not of the standard (2.2 leaves the start of a file to the
//! tool).
//!
//! The lines are read in order, and the first that only one of the languages reads decides the
//! language the file starts in. A line that both read, such as a `*` comment or an instance whose
//! master is a name, does not decide, and the scan goes on. A line that neither reads, such as one
//! that starts with `@`, stops the scan before anything is decided: the file is then read with the
//! guess below, and the reading reports the line ([`crate::diag::codes::HOST_FORMAT_UNDECIDED`]).
//!
//! Line 1 decides on its own only when it is a `simulator` statement: in a file read in SPICE mode,
//! line 1 of the main file is its title, and a title may be anything. When a later line decides
//! Spectre, the file starts in Spectre mode, and line 1 is a statement, as in a `.scs` file. When
//! nothing after line 1 decides, line 1 does, if it can; otherwise the suffix is the guess: `.scs`
//! is Spectre, as Spectre itself starts it, and anything else SPICE.
//!
//! A `simulator lang=spectre` among the first lines ([`super::switches_to_spectre`]) makes the file
//! Spectre's, whatever it starts in, as the PDKs write their model libraries: Spectre's format reads
//! both languages. A `simulator` statement after line 1 that comes before any line decides also
//! ends the scan, since what follows it is in the language it switches to: the start is then
//! guessed as above, which is how Spectre starts such a file.

use super::file_name;

/// A netlist language: what a file starts in, or what a line belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Spice,
    Spectre,
}

/// What the lines of a file tell ([`scan`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scan {
    /// The language the file starts in: told by a line, else guessed.
    pub start: Lang,
    /// The line that told it, if one did.
    pub decided_at: Option<u32>,
    /// The line, before any decided, that neither language reads, if there is one.
    pub neither: Option<u32>,
    /// Whether a `simulator lang=spectre` is among the first lines ([`super::switches_to_spectre`]).
    pub switches: bool,
}

impl Scan {
    /// Whether the file is read with Spectre's format: it starts in Spectre mode, or switches.
    pub fn spectre(&self) -> bool {
        self.start == Lang::Spectre || self.switches
    }
}

/// What one line tells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Both,
    Only(Lang),
    Neither,
    /// A `simulator` statement, which only Spectre reads, in either of its modes.
    Switch,
}

/// The statements of Spectre mode that SPICE has no word for: SPICE writes its own with a dot.
const SPECTRE_KEYWORDS: [&str; 13] = [
    "subckt",
    "inline",
    "ends",
    "include",
    "ahdl_include",
    "model",
    "parameters",
    "global",
    "library",
    "endlibrary",
    "section",
    "endsection",
    "statistics",
];

/// Tell the language of the file at `path` from its `text`.
pub fn scan(path: &str, text: &str) -> Scan {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let switches = super::switches_to_spectre(text);
    let mut first = Class::Both;
    let mut continued = false;
    let mut neither = None;
    for (k, line) in text.lines().enumerate() {
        let no = k as u32 + 1;
        // a line that a Spectre `\` continues is part of the statement before it
        let class = if continued { Class::Both } else { classify(line) };
        continued = line.trim_end().ends_with('\\');
        if no == 1 {
            if class == Class::Switch {
                return Scan { start: Lang::Spectre, decided_at: Some(1), neither: None, switches };
            }
            first = class;
            continue;
        }
        match class {
            Class::Only(lang) => return Scan { start: lang, decided_at: Some(no), neither: None, switches },
            Class::Neither => {
                neither = Some(no);
                break;
            }
            // what follows a switch is in the language it switches to, so it does not tell the
            // start: the start is guessed, as for a file that nothing decides
            Class::Switch => break,
            Class::Both => {}
        }
    }
    let (start, decided_at) = match first {
        Class::Only(lang) => (lang, Some(1)),
        _ => {
            let name = file_name(path).to_lowercase();
            let scs = name.rsplit_once('.').is_some_and(|(stem, e)| !stem.is_empty() && e == "scs");
            (if scs { Lang::Spectre } else { Lang::Spice }, None)
        }
    };
    Scan { start, decided_at, neither, switches }
}

/// What a line tells of the language it is written in.
fn classify(line: &str) -> Class {
    let l = line.trim();
    if l.is_empty() || l.starts_with('*') {
        return Class::Both;
    }
    if l.starts_with("//") {
        return Class::Only(Lang::Spectre);
    }
    if l.starts_with('+') || (l.starts_with('.') && l[1..].starts_with(|c: char| c.is_ascii_alphabetic())) {
        return Class::Only(Lang::Spice);
    }
    if l.starts_with(['@', ')', '=']) {
        return Class::Neither;
    }
    let first = l.split(|c: char| c.is_whitespace() || c == '(').next().unwrap_or("");
    if first.eq_ignore_ascii_case("simulator") {
        return Class::Switch;
    }
    if SPECTRE_KEYWORDS.contains(&first) {
        return Class::Only(Lang::Spectre);
    }
    if !first.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        return Class::Both;
    }
    // an instance whose nodes are in parentheses: one name, then `(` before any `=`
    if let Some(open) = l.find('(') {
        let before = &l[..open];
        if !before.contains('=') && before.split_whitespace().count() == 1 {
            return Class::Only(Lang::Spectre);
        }
    }
    // an instance whose value, the last word before its parameters, starts with a digit: Spectre
    // takes that word for its master, which is a name
    let words: Vec<&str> = l.split_whitespace().take_while(|w| !w.contains('=')).collect();
    if words.len() >= 3 && words[words.len() - 1].starts_with(|c: char| c.is_ascii_digit()) {
        return Class::Only(Lang::Spice);
    }
    Class::Both
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(path: &str, text: &str) -> (Lang, Option<u32>, Option<u32>, bool) {
        let s = scan(path, text);
        (s.start, s.decided_at, s.neither, s.switches)
    }

    #[test]
    fn the_first_line_that_only_one_language_reads_decides() {
        use Lang::*;
        assert_eq!(start("a.sp", "* t\n* c\nR1 a 0 1k\n"), (Spice, Some(3), None, false));
        assert_eq!(start("a.sp", "* t\nM1 d g s b nch w=1u\n.end\n"), (Spice, Some(3), None, false));
        assert_eq!(start("a.sp", "* t\nC1 a b\n+ 1p\n"), (Spice, Some(3), None, false));
        assert_eq!(start("a.sp", "* t\n// c\nR1 a 0 1k\n"), (Spectre, Some(2), None, false));
        assert_eq!(start("a.sp", "* t\nR1 (a 0) resistor r=1k\n"), (Spectre, Some(2), None, false));
        assert_eq!(start("a.sp", "* t\nsubckt inv a y\n"), (Spectre, Some(2), None, false));
        // SPICE's own parentheses come after several words, or after `=`
        assert_eq!(start("a.sp", "* t\nV1 in 0 PULSE(0 1 1n)\n"), (Spice, Some(2), None, false));
        assert_eq!(start("a.sp", "* t\nB1 o 0 V=v(in)\n"), (Spice, Some(2), None, false));
        // a line that Spectre continues with `\` does not decide on its own
        assert_eq!(start("a.scs", "* t\nX1 a b inv \\\n+ x\n"), (Spectre, None, None, false));
    }

    #[test]
    fn line_1_decides_only_as_a_switch_or_when_nothing_else_does() {
        use Lang::*;
        // the user's case: the switch on line 1 of a file that is not `.scs`
        assert_eq!(start("t.net", "simulator lang=spectre\nR1 (a 0) resistor r=1k\n"), (Spectre, Some(1), None, true));
        // a title that looks like Spectre does not decide
        assert_eq!(start("t.sp", "// my amp\nR1 a 0 1k\n"), (Spice, Some(2), None, false));
        // nothing after it decides: line 1 does, else the suffix
        assert_eq!(start("t.inc", "R1 (a 0) resistor r=1k\n"), (Spectre, Some(1), None, false));
        assert_eq!(start("t.inc", "* t\nX1 a b inv\n"), (Spice, None, None, false));
        assert_eq!(start("t.SCS", "* t\nX1 a b inv\n"), (Spectre, None, None, false));
        assert_eq!(start("t.scs", ""), (Spectre, None, None, false));
    }

    #[test]
    fn a_switch_after_line_1_makes_the_file_spectres_but_does_not_decide_its_start() {
        // as Spectre reads it: a file that is not `.scs` starts in SPICE mode and switches
        let s = scan("models.lib", "* PDK models\nsimulator lang=spectre\nmodel nch bsim4 type=n\n");
        assert_eq!((s.start, s.decided_at, s.switches, s.spectre()), (Lang::Spice, None, true, true));
        let s = scan("models.scs", "* PDK models\nsimulator lang=spice\n.model nch nmos\n");
        assert_eq!((s.start, s.decided_at, s.switches, s.spectre()), (Lang::Spectre, None, false, true));
        let s = scan("mixed.sp", "* t\nR1 a 0 1k\nsimulator lang=spectre\nR2 (a 0) resistor r=1k\n");
        assert_eq!((s.start, s.decided_at, s.switches, s.spectre()), (Lang::Spice, Some(2), true, true));
        assert!(!scan("plain.sp", "* t\nR1 a 0 1k\n").spectre());
    }

    #[test]
    fn a_line_that_neither_reads_stops_the_scan_before_a_decision_only() {
        assert_eq!(start("t.sp", "* t\n@RNL { }\nR1 a 0 1k\n"), (Lang::Spice, None, Some(2), false));
        assert_eq!(start("t.scs", "* t\n= x\n"), (Lang::Spectre, None, Some(2), false));
        // after a decision, a bad line is the reader's to report
        assert_eq!(start("t.sp", "* t\nR1 a 0 1k\n@RNL { }\n"), (Lang::Spice, Some(2), None, false));
        // on line 1, a title may be anything
        assert_eq!(start("t.sp", "@ title\nR1 a 0 1k\n"), (Lang::Spice, Some(2), None, false));
    }
}
