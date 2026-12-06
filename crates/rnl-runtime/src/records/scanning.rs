//! The records of the carrier runs of a host file, and the language version of each file (2.4, 16.1).
use std::collections::HashMap;

use crate::diag::{Diag, Extra, Sink};
use crate::host::format::Reading;
use crate::host::{LevelId, LevelKind};
use crate::interp::unit::{declared_record_version, is_read_version};

use super::{scan_run, CarrierLine};

/// The diagnostics of the scan of one carrier run, given after those of the host
/// ([`Reading::finish_record_scans`]).
pub(crate) struct PendingRun {
    diagnostics: Vec<Diag>,
}

impl Reading<'_> {
    /// Read one carrier run. Adapters call this in source order instead of choosing a
    /// language themselves. The diagnostics of the scan come after those of the host, when the
    /// records of every file have been read ([`Self::finish_record_scans`]).
    pub fn scan_records(&mut self, run: &[CarrierLine], file: &str, level: LevelId) {
        let mut sink = Sink::new();
        let records = scan_run(run, file, &mut sink);
        self.pending_records.push(PendingRun { diagnostics: sink.all().to_vec() });
        self.doc.levels[level].records.extend(records);
    }

    /// Give the diagnostics of the scans of the carrier runs, in the order of the runs; and say,
    /// for each level, whether its file is of a version this implementation reads (16.1).
    pub(crate) fn finish_record_scans(&mut self) -> Vec<bool> {
        let runs = std::mem::take(&mut self.pending_records);
        if runs.is_empty() {
            // no carrier, so no header record: every file is of the default version
            return vec![true; self.doc.levels.len()];
        }
        for run in &runs {
            for d in &run.diagnostics {
                let extra = Extra { cause: None, origin: d.origin.clone(), in_package: d.in_package.clone() };
                self.sink.add(d.severity, d.code, d.message.clone(), d.loc.clone(), extra);
            }
        }
        let scanned: Vec<_> = self.doc.levels.iter().map(|level| &level.records).collect();
        let mut declarations = HashMap::new();
        for (level, records) in scanned.iter().enumerate() {
            if self.doc.levels[level].kind != LevelKind::File {
                continue;
            }
            let Some(first) = records.first() else { continue };
            let at = first.loc(0);
            let earlier = scanned.iter().enumerate().any(|(other, records)| {
                self.doc.file_level(other) == level
                    && records.iter().any(|record| {
                        let loc = record.loc(0);
                        (loc.line, loc.col) < (at.line, at.col)
                    })
            });
            if !earlier {
                if let Some((version, _)) = declared_record_version(&first.text) {
                    declarations.insert(level, version);
                }
            }
        }
        (0..self.doc.levels.len())
            .map(|level| {
                let mut file = self.doc.file_level(level);
                loop {
                    if let Some(version) = declarations.get(&file) {
                        return is_read_version(version);
                    }
                    match self.doc.levels[file].parent {
                        Some(parent) => file = self.doc.file_level(parent),
                        None => return true,
                    }
                }
            })
            .collect()
    }
}
