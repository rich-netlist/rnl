//! Effective GROUP members, after symbols and final set changes (11.5).
use std::collections::HashSet;

use super::obj::{ObjData, ObjId, SceneId};
use super::scene::GroupFact;
use super::Interp;

impl Interp<'_> {
    pub(super) fn group_disabled(&mut self, scene: SceneId, group: &GroupFact) -> bool {
        let (handle, priority) = match group.table {
            Some(table) => match self.o(table) {
                ObjData::Constraint(data) => (table, data.priority_param),
                _ => return true,
            },
            None => (group.set, None),
        };
        self.eff_priority(scene, priority, &group.chain, Some(handle)) == super::obj::Priority::Disabled
            || (group.table.is_some()
                && self.scenes[scene].prioritys.iter().any(|fact| fact.target == group.set)
                && self.eff_priority(scene, None, &group.chain, Some(group.set)) == super::obj::Priority::Disabled)
    }

    pub(super) fn failed_group(&self, group: &GroupFact) -> bool {
        if let Some(table) = group.table {
            let ObjData::Constraint(data) = self.o(table) else { return true };
            if data.failed
                || self.is_failed(table)
                || data.status == Some("ignored")
                || data.table.as_ref().is_none_or(|rows| rows.points().len() < 2)
            {
                return true;
            }
        }
        group.too_many || self.failed_body(&group.site) || self.is_failed(group.set)
    }

    /// The members of the groups of a level, once they are known, counted toward the limits of the
    /// run (1.6): a group with more members than one statement may stand for, or whose members
    /// would make more facts than a run may, fails with an error at its statement.
    pub(super) fn count_group_members(&mut self, scene: SceneId) {
        for k in 0..self.scenes[scene].groups.len() {
            let group = self.scenes[scene].groups[k].clone();
            if self.failed_group(&group) || self.group_disabled(scene, &group) {
                continue;
            }
            let most = self.limits.per_statement;
            let n = self.members_upto(scene, &group, most).len();
            if n > most {
                let site = Some(group.site.clone());
                self.diag_site(
                    crate::diag::Severity::Error,
                    crate::diag::codes::CONSTRAINT_EXPANSION_TOO_MANY,
                    &site,
                    group.off,
                    format!("GROUP exceeds this implementation's limit of {most} members in one statement (3.7, 11.5)"),
                );
            } else if self.facts_over(n) {
                self.facts_error_site(&Some(group.site.clone()), group.off, n);
            } else {
                self.made.facts += n;
                continue;
            }
            self.scenes[scene].groups[k].too_many = true;
        }
    }

    pub(super) fn group_members(&mut self, scene: SceneId, group: &GroupFact) -> Vec<ObjId> {
        self.members_upto(scene, group, usize::MAX)
    }

    /// The members of a group, `most` and one more at most.
    fn members_upto(&mut self, scene: SceneId, group: &GroupFact, most: usize) -> Vec<ObjId> {
        let mut out = Vec::new();
        let mut active = HashSet::new();
        let mut stack = vec![(group.set, false)];
        while let Some((written, leaving)) = stack.pop() {
            if out.len() > most {
                break;
            }
            let object = self.scene_value(written);
            if leaving {
                active.remove(&object);
                continue;
            }
            if self.is_failed(written) || self.is_failed(object) {
                continue;
            }
            let children = if self.is_set(object) {
                vec![object]
            } else if let ObjData::Usage(usage) = self.o(object) {
                if self.scenes[scene].symbol.contains_key(&object) {
                    out.push(object);
                    continue;
                }
                usage.roles.iter().map(|(_, filler)| *filler).collect()
            } else {
                out.push(object);
                continue;
            };
            // Guard only the current path: another occurrence of a usage still contributes
            // its roles, in their original order, including repeated members (5.2).
            if !active.insert(object) {
                continue;
            }
            stack.push((object, true));
            let mut members = Vec::new();
            for child in children {
                for member in self.scene_input_members(scene, child, Some(&group.site)) {
                    if !member.dependencies.iter().any(|dependency| self.is_failed(*dependency)) {
                        members.push((member.object, false));
                    }
                }
            }
            stack.extend(members.into_iter().rev());
        }
        out
    }
}
