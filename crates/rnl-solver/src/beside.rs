//! Turn a symbol whose pin a fact puts on another's to match it.

use rnl_runtime::geom::Orient;
use rnl_runtime::problem::{Axis, FactKind, LevelProblem, PointRef};

use crate::search::preference;
use crate::structure::{PinKey, Structure};

pub(crate) fn face(s: &Structure, ori: &mut [Orient]) {
    for (from, to, pairs) in &s.pin_pairs {
        pair(s, *from, *to, pairs, ori);
    }
}

#[allow(dead_code)]
pub(crate) fn follow(s: &Structure, k: usize, ori: &mut [Orient]) {
    for (from, to, pairs) in s.pin_pairs.iter().filter(|p| p.1 == k) {
        pair(s, *from, *to, pairs, ori);
    }
}

fn pair(s: &Structure, from: usize, to: usize, pairs: &[(Orient, Orient)], ori: &mut [Orient]) {
    let alone = s.class_of(to).is_some_and(|c| s.open.classes[c].members.len() == 1);
    let a = ori[from];
    if !alone || pairs.contains(&(a, ori[to])) {
        return;
    }
    let mut allowed: Vec<Orient> = pairs.iter().filter(|(x, _)| *x == a).map(|(_, b)| *b).collect();
    allowed.sort_by_key(|v| preference(*v));
    if let Some(&b) = allowed.first() {
        ori[to] = b;
    }
}

#[allow(dead_code)]
pub(crate) fn on_pin(problem: &LevelProblem, kept: &[usize], k: usize) -> Option<(PinKey, usize)> {
    let pins = |axis: Axis| {
        kept.iter().filter_map(move |&f| {
            let FactKind::Align { axis: a, members } = &problem.facts.get(f)?.kind else { return None };
            let [PointRef::Pin { object: o1, pin: p1, .. }
            | PointRef::SymbolPin { object: o1, pin: p1, .. }
            | PointRef::PinPosition { object: o1, pin: p1, .. }, PointRef::Pin { object: o2, pin: p2, .. }
            | PointRef::SymbolPin { object: o2, pin: p2, .. }
            | PointRef::PinPosition { object: o2, pin: p2, .. }] = members.as_slice()
            else {
                return None;
            };
            if *a != axis || o1 == o2 {
                return None;
            }
            if *o2 == k {
                Some(((*o1, *p1), *p2))
            } else if *o1 == k {
                Some(((*o2, *p2), *p1))
            } else {
                None
            }
        })
    };
    let ys: Vec<(PinKey, usize)> = pins(Axis::Y).collect();
    pins(Axis::X).find(|x| ys.contains(x))
}
