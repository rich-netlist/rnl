//! The limits of this implementation on what one run of the interpreter makes (1.6). Input past
//! a limit gives an error at the statement that passes it, never a crash or a result cut short
//! in silence. A run is one reading of the levels it reads, so a viewer that reads one level at a
//! time counts that level alone.
//!
//! The values leave room for large real designs: the largest measured locally reach about 39k
//! facts and 12k usages in a run, and a statement of a real design stands for at most a few
//! hundred constraints. A constraint made from a statement costs about 2.7 KiB natively and
//! 3 KiB in the WebAssembly module while a document is read, so a run at the limit of facts
//! stays below 1 GiB in either.

use std::rc::Rc;

use crate::diag::{codes, DiagId, Extra, Loc, Severity};

use super::ctx::Ctx;
use super::Interp;

/// How many constraints one statement stands for (14.1), or members one GROUP has (11.5), at most.
pub const MOST_PER_STATEMENT: usize = 10_000;
/// How many facts a run makes at most: coordinates, orientations, constraints and the members of
/// groups.
pub const MOST_FACTS: usize = 300_000;
/// How many usages a run makes at most (9.4).
pub const MOST_USAGES: usize = 200_000;

/// The limits a run keeps: the implementation's, or smaller ones that a test sets.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limits {
    pub per_statement: usize,
    pub facts: usize,
    pub usages: usize,
}

#[cfg(test)]
thread_local! {
    /// Limits for the runs of this thread, in place of the implementation's.
    pub(crate) static TESTED: std::cell::Cell<Option<Limits>> = const { std::cell::Cell::new(None) };
}

impl Limits {
    pub(crate) fn of_run() -> Limits {
        #[cfg(test)]
        if let Some(limits) = TESTED.with(std::cell::Cell::get) {
            return limits;
        }
        Limits { per_statement: MOST_PER_STATEMENT, facts: MOST_FACTS, usages: MOST_USAGES }
    }
}

/// What a run has made toward its limits, and the error given when it passed one.
#[derive(Default)]
pub(crate) struct Made {
    pub facts: usize,
    pub usages: usize,
    facts_past: Option<DiagId>,
    usages_past: Option<DiagId>,
}

impl Interp<'_> {
    /// Whether `n` more facts pass the limit of the run, or a statement before passed it.
    pub(super) fn facts_over(&self, n: usize) -> bool {
        self.made.facts_past.is_some() || self.made.facts.saturating_add(n) > self.limits.facts
    }

    /// The error of the statement written at `ctx` whose `n` facts pass the limit of the run.
    pub(super) fn facts_error(&mut self, ctx: &Ctx, off: usize, n: usize) -> DiagId {
        let at = (self.rec_loc(ctx.rec, off), ctx.origin.to_string(), self.ctx_pkg(ctx));
        self.facts_error_at(at, n)
    }

    /// The error of the statement at `site` whose `n` facts pass the limit of the run.
    pub(super) fn facts_error_site(&mut self, site: &Option<Rc<Ctx>>, off: usize, n: usize) -> DiagId {
        if let Some(c) = site {
            self.note_failed_at(c.rec, off, false);
        }
        let at = self.site_loc(site, off);
        self.facts_error_at(at, n)
    }

    /// The first statement past the limit of facts gets the error; each later one that makes facts
    /// fails because of it.
    fn facts_error_at(&mut self, (loc, origin, in_package): (Option<Loc>, String, String), n: usize) -> DiagId {
        if let Some(first) = self.made.facts_past {
            return first;
        }
        let msg = format!(
            "this statement's {n} {} would make the facts of this reading more than {}, a limit of this \
             implementation; it fails, and so does each later statement that makes facts (1.6)",
            if n == 1 { "fact" } else { "facts" },
            self.limits.facts
        );
        let d =
            self.sink.add(Severity::Error, codes::FACTS_TOO_MANY, msg, loc, Extra { cause: None, origin, in_package });
        self.made.facts_past = Some(d);
        d
    }

    /// The error of an application written at `ctx` that would make more usages than the limit of
    /// the run, `None` while there is room. The first gets the error; each later one fails because
    /// of it.
    pub(super) fn usages_over(&mut self, ctx: &Ctx, off: usize) -> Option<DiagId> {
        if self.made.usages < self.limits.usages {
            return None;
        }
        if let Some(first) = self.made.usages_past {
            return Some(first);
        }
        let msg = format!(
            "this application would make the usages of this reading more than {}, a limit of this \
             implementation; it fails, and so does each later application (1.6)",
            self.limits.usages
        );
        let d = self.err(ctx, codes::USAGES_TOO_MANY, msg, off);
        self.made.usages_past = Some(d);
        Some(d)
    }
}

#[cfg(test)]
mod tests {
    use super::{Limits, TESTED};
    use crate::diag::{codes, Code, Severity, Sink};
    use crate::host::{Dialect, HostDocument, Instance, Level, LevelKind};
    use crate::records::{package_lines, scan_run};
    use crate::source::MemoryProvider;
    use crate::{interpret, Options};

    /// The codes of the errors of `statements`, read in one record with R1 … R20, under `limits`.
    fn errors(limits: Limits, statements: &str) -> Vec<Code> {
        let mut sink = Sink::new();
        let mut main = Level::new(LevelKind::File, "limits.sp", "limits.sp", "limits.sp");
        main.circuit = true;
        for k in 1..=20 {
            main.instances.push(Instance {
                name: format!("R{k}"),
                letter: Some('R'),
                nodes: vec![format!("a{k}"), "0".into()],
                value: Some("1k".into()),
                file: "limits.sp".into(),
                line: k as u32,
                order: k as usize,
                default_terminals: Some(vec!["p".into(), "n".into()]),
                ..Instance::default()
            });
        }
        let records = format!("@RNL(type=\"header\") {{ @VERSION(\"0.4\")}}\n@RNL {{\n{statements}}}");
        main.records = scan_run(&package_lines(&records), "limits.sp", &mut sink);
        let dialect = Dialect { name: "spice".into(), case_sensitive: false, ground_aliases: vec![] };
        TESTED.with(|tested| tested.set(Some(limits)));
        let read = interpret(
            HostDocument::new(main, dialect),
            &MemoryProvider::new(),
            &Options { std: false, ..Options::default() },
            sink,
        );
        TESTED.with(|tested| tested.set(None));
        read.sink.all().iter().filter(|d| d.severity == Severity::Error).map(|d| d.code).collect()
    }

    const ROOMY: Limits = Limits { per_statement: 1000, facts: 1000, usages: 1000 };

    #[test]
    fn a_statement_stands_for_as_many_constraints_as_the_limit_and_no_more() {
        let order = "  {{#R1 #R2 #R3 #R4 #R5} {#R6 #R7 #R8 #R9 #R10}} @ORDER(\"left-to-right\");\n";
        assert_eq!(errors(Limits { per_statement: 25, ..ROOMY }, order), []);
        assert_eq!(errors(Limits { per_statement: 24, ..ROOMY }, order), [codes::CONSTRAINT_EXPANSION_TOO_MANY]);
    }

    #[test]
    fn a_run_makes_as_many_facts_as_the_limit_and_the_statement_past_it_fails_with_those_after() {
        // a PLACE of two coordinates, and three statements of 25 constraints each, made later
        let order = "  {{#R1 #R2 #R3 #R4 #R5} {#R6 #R7 #R8 #R9 #R10}} @ORDER(\"left-to-right\");\n";
        let statements = format!("  #R11 @PLACE(0, 0);\n{order}{order}{order}");
        assert_eq!(errors(Limits { facts: 77, ..ROOMY }, &statements), []);
        // the last ORDER passes it
        assert_eq!(errors(Limits { facts: 76, ..ROOMY }, &statements), [codes::FACTS_TOO_MANY]);
        // the second ORDER passes it, and the third fails because of it: one error of the limit
        let read = errors(Limits { facts: 30, ..ROOMY }, &statements);
        assert_eq!(read.iter().filter(|&&c| c == codes::FACTS_TOO_MANY).count(), 1, "{read:?}");
    }

    #[test]
    fn the_members_of_a_group_count_toward_both_limits() {
        // %s4 stands for R1 and R2 sixteen times over: 32 members
        let sets = "  %s0 = {#R1 #R2};\n  %s1 = {%s0 %s0};\n  %s2 = {%s1 %s1};\n  %s3 = {%s2 %s2};\n  \
                    %s4 = {%s3 %s3};\n  %s4 @GROUP;\n";
        assert_eq!(errors(ROOMY, sets), []);
        assert_eq!(errors(Limits { per_statement: 31, ..ROOMY }, sets), [codes::CONSTRAINT_EXPANSION_TOO_MANY]);
        assert_eq!(errors(Limits { facts: 31, ..ROOMY }, sets), [codes::FACTS_TOO_MANY]);
    }

    #[test]
    fn a_run_makes_as_many_usages_as_the_limit_and_no_more() {
        let statements =
            "  $D = @DEFINE(roles=[\"a\"]) {};\n  #R1 @AS $D;\n  #R2 @AS $D;\n  #R3 @AS $D;\n  #R4 @AS $D;\n";
        assert_eq!(errors(Limits { usages: 4, ..ROOMY }, statements), []);
        let read = errors(Limits { usages: 2, ..ROOMY }, statements);
        assert_eq!(read.iter().filter(|&&c| c == codes::USAGES_TOO_MANY).count(), 1, "{read:?}");
    }
}
