//! CURRENT-directed ordering and placement of ports and unmarked elements.

use crate::budget::Cx;
use std::collections::{BTreeMap, BTreeSet};

use rnl_runtime::geom::Orient;

use crate::search::stub_on_body;
use crate::structure::{FreeClass, Structure};

pub(crate) fn current_order(s: &Structure, class: &FreeClass) -> Vec<(Orient, u8)> {
    let ok = |v: Orient| class.members.iter().all(|&(m, label)| !stub_on_body(s, m, v.then(label)));
    let rank = |v: Orient| {
        let mut worst = 0u8;
        for &(m, label) in &class.members {
            if s.objects[m].left_free {
                continue;
            }
            let o = v.then(label);
            for ((_, pin), out) in s.currents.range((m, 0)..(m + 1, 0)) {
                let Some(e) = s.exit(m, *pin, o) else { continue };
                let with = if *out { (0, -1) } else { (0, 1) };
                worst = worst.max(if e == with {
                    0
                } else if e == (-with.0, -with.1) {
                    2
                } else {
                    1
                });
            }
        }
        worst
    };
    let mut out: Vec<(Orient, u8)> =
        Orient::ALL.into_iter().filter(|v| class.allows(*v) && ok(*v)).map(|v| (v, rank(v))).collect();
    if out.is_empty() {
        out = class.allowed.iter().map(|&v| (v, rank(v))).collect();
    }
    out.sort_by_key(|(_, r)| *r);
    out
}

pub(crate) fn current_ranks(s: &Structure) -> Vec<Vec<(Orient, u8)>> {
    s.open.classes.iter().map(|class| current_order(s, class)).collect()
}

pub(crate) fn move_rank(
    ranks: &[Vec<(Orient, u8)>],
    from: &crate::tree::Arrangement,
    to: &crate::tree::Arrangement,
) -> u8 {
    let mut worst = 0;
    for (c, values) in ranks.iter().enumerate() {
        let (Some(a), Some(b)) = (from.values.get(c), to.values.get(c)) else { continue };
        if a != b {
            worst = worst.max(values.iter().find(|(v, _)| v == b).map_or(2, |(_, r)| *r));
        }
    }
    worst
}

pub(crate) fn levels(cx: Cx<'_>, s: &Structure, level: &mut BTreeMap<usize, i64>) {
    if s.depth.is_none() {
        return;
    }
    let c = &s.connections;
    let marked = |k: usize| (0..s.pins(k).len()).any(|p| s.currents.contains_key(&(k, p)));
    let free: Vec<usize> = s.elements.iter().copied().filter(|&k| !marked(k)).collect();
    let mut placed: BTreeSet<usize> = s.elements.iter().copied().filter(|&k| marked(k)).collect();
    if placed.is_empty() {
        return;
    }
    loop {
        let mut found: Vec<(usize, i64)> = Vec::new();
        for &k in free.iter().filter(|k| !placed.contains(k)) {
            if !cx.permit(crate::budget::Step::Structure, s.pins(k).len()) {
                return;
            }
            let mut nets: Vec<usize> =
                (0..s.pins(k).len()).flat_map(|p| c.nets_of.get(&(k, p)).into_iter().flatten().copied()).collect();
            nets.sort_by_key(|&i| (c.nets[i].pins.len(), i));
            nets.dedup();
            for i in nets {
                let there: BTreeSet<usize> =
                    c.nets[i].pins.iter().map(|q| q.0).filter(|&q| q != k && placed.contains(&q)).collect();
                let mut ls: Vec<i64> = there.iter().filter_map(|q| level.get(q).copied()).collect();
                if ls.is_empty() {
                    continue;
                }
                ls.sort_unstable();
                found.push((k, ls[(ls.len() - 1) / 2]));
                break;
            }
        }
        if found.is_empty() {
            return;
        }
        for (k, l) in found {
            level.insert(k, l);
            placed.insert(k);
        }
    }
}
