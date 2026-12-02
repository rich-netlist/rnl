//! The layered score of a routed candidate: each layer the weighted sum of its objectives, layers
//! compared lexicographically within their tolerances, ties by the canonical code (plan 5.8).
//!
//! The objectives are measured by the score functions of their table (`crate::objectives`) on
//! the candidate as it will be drawn: the positions and orientations the coordinate LP gave it
//! (`crate::coords`) and its wires, those routed for the ROUTEs (`crate::route`) and those written
//! (13.1), drawn by their mode. Before routing, the routing objectives measure the straight
//! connections of each net; that is the estimate the driver picks the candidates to route by.
//!
//! **The order of candidates** ([`order`]) has four counts ahead of the objectives, as the
//! solver's own rules rank after every fact and before every objective (8.5, 11.7): first the
//! pairs of symbols that overlap; then what crowds the drawing ([`crowding`]): the gaps between
//! neighbours in a row that the facts kept left out of the candidate, and the texts drawn over
//! another symbol; then the places where the wires mislead ([`misleading`]): lines that touch or
//! overlap make no connection (13.2), so wires of different nets that do, a pin on a wire of
//! another net, or a wire through a symbol read as what they are not; then the joins that routing
//! left undone, a ROUTE (13.7) being a request of the file and the objectives only preferences of
//! the solver. The wires routed avoid all of it by themselves; the count is there for the wires
//! written (13.1), which the placement moves and their mode draws. Among candidates equal in the
//! four, the layers decide as `crate::objectives::Active::rank` does: layer by layer, the
//! candidates within the layer's tolerance of its least value kept, the canonical code breaking
//! what is left tied. An objective that is off has no layer, so it neither ranks nor breaks ties.

use std::collections::{BTreeMap, BTreeSet};

use num_traits::{One, Zero};
use rnl_runtime::geom::Orient;
use rnl_runtime::problem::{LevelProblem, PointRef};

use crate::coords::solid;
use crate::objectives::{Active, Drawing, Routed, View};
use crate::rational::{int, Q};
use crate::resolve::Geometry;
use crate::route::{written_path, Routing};
use crate::search::RelKind;
use crate::structure::Structure;

/// A candidate as the order of candidates sees it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Entry {
    /// None means scoreable; Some identifies an unevaluable written wire.
    pub written_path_error: Option<usize>,
    pub annotation_error: Option<crate::annotation::AnnotationError>,
    /// The pairs of symbols that overlap.
    pub overlaps: usize,
    /// What crowds the drawing ([`crowding`]): the gaps between neighbours left out, and the texts
    /// over another symbol.
    pub crowding: usize,
    /// The false joins ([`false_joins`]): the places where the wires mislead, and in 0.4 the wires
    /// through a symbol; before routing, those of the wires written.
    pub misleading: usize,
    /// The joins routing left undone (`Routing::joins_left`); 0 before routing.
    pub joins_left: usize,
    /// The value of each layer of the objectives in force.
    pub layers: Vec<Q>,
    /// The canonical code (`crate::search::Candidate::code`).
    pub code: Vec<u32>,
}

/// The wires a routed candidate is drawn with, as the routing objectives measure them: the wires
/// routed, each with its net, and the wires written, drawn by their mode. A wire written on a
/// net that a ROUTE asks for counts as of that net, so that the routed wires that meet it do not
/// count as crossing another net.
pub(crate) fn drawn(problem: &LevelProblem, s: &Structure, g: &Geometry, routing: &Routing) -> Result<Routed, usize> {
    let drawn = &s.connections.drawn;
    // a net by the first entry drawn with its name
    let mut first_by_name: BTreeMap<&str, usize> = BTreeMap::new();
    for (idx, e) in drawn.iter().enumerate() {
        first_by_name.entry(e.net.as_str()).or_insert(idx);
    }
    let net = |d: usize| drawn.get(d).and_then(|x| first_by_name.get(x.net.as_str()).copied()).unwrap_or(d);
    let mut paths: Vec<(usize, Vec<[Q; 2]>)> =
        routing.drawn.iter().zip(&routing.paths).map(|(d, path)| (net(*d), path.clone())).collect();
    let first_written = drawn.len().saturating_sub(problem.wires.len());
    for w in 0..problem.wires.len() {
        if s.language04 && !crate::budget::permit(crate::budget::Step::Structure, 1) {
            break;
        }
        if let Some(path) = written_path(problem, g, w).map_err(|error| error.wire)? {
            paths.push((net(first_written + w), path));
        }
    }
    Ok(Routed { paths })
}

/// The value of each layer of the objectives in force on a placed candidate: with `routed`, the
/// routing objectives measure its wires; without, the straight connections of each net.
pub(crate) fn layers(s: &Structure, origins: &[[Q; 2]], g: &Geometry, routed: Option<&Routed>) -> Vec<Q> {
    let view = View { s, at: origins, orient: &g.orient };
    s.active.score(&view, routed)
}

/// The places where the wires of a candidate, drawn as they will be (`routed`: the wires routed and
/// the wires written, by their mode), read as what they are not. Lines that touch, cross or
/// overlap make no connection (13.2), and a reader takes wires that touch for connected, so each
/// of these counts once:
///
/// - two segments of different nets on one line that share a stretch of it, or an end;
/// - two segments of different nets, not on one line, that meet at an end or a bend of one of
///   them (where they meet inside both, they cross: that is the objective `crossings`);
/// - a pin on a segment of a net it is not on: the net of a pin is known from its ROUTE, a wire
///   written on that one net that ends at it, or a usage that attaches its symbol to the net (12.1,
///   `Connections::nets_of`), and in 0.4 from the netlist, which the problem holds
///   ([`LevelProblem::nets`]), so that a wire over a pin of a net that nothing draws counts too.
///   Before 0.4 the problem holds no connections of the netlist, and such a pin, or one that only
///   the wire of a bus reaches, is on no net known. A pin of a symbol that the solution leaves free,
///   which is not drawn, is not counted (`crate::structure::ObjectInfo::left_free`);
/// - a segment through the inside of a symbol's box over some length, but one that ends at a pin
///   of that symbol inside its box, which has no other way to the pin.
///
/// Nets are compared by name, a wire of a bus being on each of its nets: two wires are of
/// different nets when they share none. A wire on no net is left out.
pub(crate) fn misleading(
    problem: &LevelProblem,
    s: &Structure,
    origins: &[[Q; 2]],
    g: &Geometry,
    routed: &Routed,
) -> usize {
    let drawn = &s.connections.drawn;
    let first_written = drawn.len().saturating_sub(problem.wires.len());
    // the nets of an entry of `drawn`: a ROUTE's, or a wire written's
    let nets_of = |d: usize| -> BTreeSet<&str> {
        match d.checked_sub(first_written).and_then(|w| problem.wires.get(w)) {
            Some(w) => w.nets.iter().map(String::as_str).collect(),
            None => drawn.get(d).map(|e| e.net.as_str()).into_iter().collect(),
        }
    };
    let nets: Vec<BTreeSet<&str>> = routed.paths.iter().map(|(d, _)| nets_of(*d)).collect();
    let segments: Vec<(usize, &[Q; 2], &[Q; 2])> = routed
        .paths
        .iter()
        .enumerate()
        .filter(|(i, _)| !nets[*i].is_empty())
        .flat_map(|(i, (_, path))| path.windows(2).map(move |w| (i, &w[0], &w[1])))
        .filter(|(_, a, b)| a != b)
        .collect();
    let mut h_by_y: BTreeMap<&Q, Vec<(&Q, &Q, usize)>> = BTreeMap::new();
    let mut v_by_x: BTreeMap<&Q, Vec<(&Q, &Q, usize)>> = BTreeMap::new();
    let mut oblique: Vec<usize> = Vec::new();
    for (idx, &(i, a, b)) in segments.iter().enumerate() {
        if a[1] == b[1] {
            let (lo, hi) = span(a, b, 0);
            h_by_y.entry(&a[1]).or_default().push((lo, hi, i));
        } else if a[0] == b[0] {
            let (lo, hi) = span(a, b, 1);
            v_by_x.entry(&a[0]).or_default().push((lo, hi, i));
        } else {
            oblique.push(idx);
        }
    }
    let mut h_max_len: BTreeMap<&Q, Q> = BTreeMap::new();
    let mut count = 0;
    for (&y, list) in &mut h_by_y {
        list.sort_by(|a, b| a.0.cmp(b.0));
        let mut ml = Q::zero();
        for &(lo, hi, _) in list.iter() {
            let len = hi - lo;
            if len > ml {
                ml = len;
            }
        }
        h_max_len.insert(y, ml);
        for (m, &(_, hi_a, i)) in list.iter().enumerate() {
            if s.language04 && !crate::budget::permit(crate::budget::Step::Structure, 1) {
                return count;
            }
            for &(lo_c, _, j) in &list[m + 1..] {
                if lo_c > hi_a {
                    break;
                }
                if nets[i].is_disjoint(&nets[j]) {
                    count += 1;
                }
            }
        }
    }
    let mut v_max_len: BTreeMap<&Q, Q> = BTreeMap::new();
    for (&x, list) in &mut v_by_x {
        list.sort_by(|a, b| a.0.cmp(b.0));
        let mut ml = Q::zero();
        for &(lo, hi, _) in list.iter() {
            let len = hi - lo;
            if len > ml {
                ml = len;
            }
        }
        v_max_len.insert(x, ml);
        for (m, &(_, hi_a, i)) in list.iter().enumerate() {
            if s.language04 && !crate::budget::permit(crate::budget::Step::Structure, 1) {
                return count;
            }
            for &(lo_c, _, j) in &list[m + 1..] {
                if lo_c > hi_a {
                    break;
                }
                if nets[i].is_disjoint(&nets[j]) {
                    count += 1;
                }
            }
        }
    }
    // H-V touches: Pass 1 checks H endpoints (hx0, y) and (hx1, y) against V segments at x == hx.
    for (&y, list) in &h_by_y {
        for &(hx0, hx1, i) in list {
            if s.language04 && !crate::budget::permit(crate::budget::Step::Structure, 1) {
                return count;
            }
            for hx in [hx0, hx1] {
                if let Some(vs) = v_by_x.get(hx) {
                    let cutoff = y - &v_max_len[hx];
                    let start = vs.partition_point(|&(vy0, _, _)| vy0 < &cutoff);
                    for &(vy0, vy1, j) in &vs[start..] {
                        if vy0 > y {
                            break;
                        }
                        if y <= vy1 && nets[i].is_disjoint(&nets[j]) {
                            count += 1;
                        }
                    }
                }
            }
        }
    }
    // Pass 2 checks V endpoints (x, vy0) and (x, vy1) strictly inside H segments (hx0 < x < hx1)
    // so corners (x == hx0 or x == hx1) counted in Pass 1 are never double-counted.
    for (&x, list) in &v_by_x {
        for &(vy0, vy1, j) in list {
            if s.language04 && !crate::budget::permit(crate::budget::Step::Structure, 1) {
                return count;
            }
            for vy in [vy0, vy1] {
                if let Some(hs) = h_by_y.get(vy) {
                    let cutoff = x - &h_max_len[vy];
                    let start = hs.partition_point(|&(hx0, _, _)| hx0 < &cutoff);
                    for &(hx0, hx1, i) in &hs[start..] {
                        if hx0 >= x {
                            break;
                        }
                        if x < hx1 && nets[i].is_disjoint(&nets[j]) {
                            count += 1;
                        }
                    }
                }
            }
        }
    }
    for (pos, &idx) in oblique.iter().enumerate() {
        if s.language04 && !crate::budget::permit(crate::budget::Step::Structure, segments.len()) {
            return count;
        }
        let (i, a, b) = segments[idx];
        for (other, &(j, c, d)) in segments.iter().enumerate() {
            if other == idx || (c[0] != d[0] && c[1] != d[1] && oblique[..pos].contains(&other)) {
                continue;
            }
            if nets[i].is_disjoint(&nets[j]) && touch(a, b, c, d) {
                count += 1;
            }
        }
    }
    // the nets of each pin: those the level draws, and every net of the netlist the pin is on,
    // drawn or not, which a problem of 0.4 holds (and an earlier one does not)
    let mut pins: BTreeMap<(usize, usize), BTreeSet<&str>> = BTreeMap::new();
    for (&pin, on) in &s.connections.nets_of {
        pins.entry(pin)
            .or_default()
            .extend(on.iter().filter_map(|&i| s.connections.nets.get(i)).map(|n| n.name.as_str()));
    }
    for net in &problem.nets {
        for r in &net.pins {
            if let PointRef::Pin { object, pin, .. } | PointRef::SymbolPin { object, pin, .. } = r {
                pins.entry((*object, *pin)).or_default().insert(net.name.as_str());
            }
        }
    }
    let mut pin_pts: Vec<([Q; 2], &BTreeSet<&str>)> = Vec::new();
    for (&(k, pin), names) in pins.iter().filter(|((k, _), _)| s.objects.get(*k).is_some_and(|o| !o.left_free)) {
        if names.is_empty() {
            continue;
        }
        if let Some(p) = s.pin_at(origins, &g.orient, k, pin) {
            pin_pts.push((p, names));
        }
    }
    pin_pts.sort_by(|a, b| a.0[0].cmp(&b.0[0]).then_with(|| a.0[1].cmp(&b.0[1])));
    let mut pins_by_y: BTreeMap<&Q, Vec<(&Q, &BTreeSet<&str>)>> = BTreeMap::new();
    let mut pins_by_x: BTreeMap<&Q, Vec<(&Q, &BTreeSet<&str>)>> = BTreeMap::new();
    for (p, names) in &pin_pts {
        pins_by_y.entry(&p[1]).or_default().push((&p[0], *names));
        pins_by_x.entry(&p[0]).or_default().push((&p[1], *names));
    }
    for &(i, a, b) in &segments {
        if s.language04 && !crate::budget::permit(crate::budget::Step::Structure, 1) {
            return count;
        }
        let (lo_x, hi_x) = span(a, b, 0);
        if a[1] == b[1] {
            if let Some(row) = pins_by_y.get(&a[1]) {
                let start = row.partition_point(|&(px, _)| px < lo_x);
                for &(px, names) in &row[start..] {
                    if px > hi_x {
                        break;
                    }
                    if nets[i].is_disjoint(names) {
                        count += 1;
                    }
                }
            }
        } else if a[0] == b[0] {
            if let Some(col) = pins_by_x.get(&a[0]) {
                let (lo_y, hi_y) = span(a, b, 1);
                let start = col.partition_point(|&(py, _)| py < lo_y);
                for &(py, names) in &col[start..] {
                    if py > hi_y {
                        break;
                    }
                    if nets[i].is_disjoint(names) {
                        count += 1;
                    }
                }
            }
        } else {
            let start = pin_pts.partition_point(|(p, _)| &p[0] < lo_x);
            for (p, names) in &pin_pts[start..] {
                if &p[0] > hi_x {
                    break;
                }
                if nets[i].is_disjoint(names) && on_segment(p, a, b) {
                    count += 1;
                }
            }
        }
    }
    if !s.language04 {
        count += wire_over_symbol(problem, s, origins, g, routed);
    }
    count
}

/// The false joins of a candidate: the places where its wires read as connected where they are
/// not ([`misleading`]), and in a level of 0.4, where [`misleading`] leaves them to the objective
/// `wire_over_symbol`, the wires through a symbol ([`wire_over_symbol`]). A drawing with one is
/// wrong, not a worse preference, so it ranks before every objective, configured or not ([`order`]).
pub(crate) fn false_joins(
    problem: &LevelProblem,
    s: &Structure,
    origins: &[[Q; 2]],
    g: &Geometry,
    routed: &Routed,
) -> usize {
    let through = if s.language04 { wire_over_symbol(problem, s, origins, g, routed) } else { 0 };
    misleading(problem, s, origins, g, routed) + through
}

/// Segments through symbol interiors, excluding leads ending at an internal pin.
pub(crate) fn wire_over_symbol(
    problem: &LevelProblem,
    s: &Structure,
    origins: &[[Q; 2]],
    g: &Geometry,
    routed: &Routed,
) -> usize {
    let drawn = &s.connections.drawn;
    let first_written = drawn.len().saturating_sub(problem.wires.len());
    // the nets of an entry of `drawn`: a ROUTE's, or a wire written's
    let nets_of = |d: usize| -> BTreeSet<&str> {
        match d.checked_sub(first_written).and_then(|w| problem.wires.get(w)) {
            Some(w) => w.nets.iter().map(String::as_str).collect(),
            None => drawn.get(d).map(|e| e.net.as_str()).into_iter().collect(),
        }
    };
    let nets: Vec<BTreeSet<&str>> = routed.paths.iter().map(|(d, _)| nets_of(*d)).collect();
    let segments: Vec<(&Q, &Q, &[Q; 2], &[Q; 2])> = routed
        .paths
        .iter()
        .enumerate()
        .filter(|(i, _)| !nets[*i].is_empty())
        .flat_map(|(_, (_, path))| path.windows(2).map(|w| (&w[0], &w[1])))
        .filter(|(a, b)| a != b)
        .map(|(a, b)| {
            let (lo, hi) = span(a, b, 0);
            (lo, hi, a, b)
        })
        .collect();
    if segments.is_empty() {
        return 0;
    }
    let mut bodies: Vec<([Q; 4], Vec<[Q; 2]>)> = Vec::new();
    let mut max_w = Q::zero();
    let mut max_h = Q::zero();
    for k in (0..s.objects.len()).filter(|&k| solid(s, k)) {
        let Some(b) = s.box_at(origins, &g.orient, k) else { continue };
        let w = &b[2] - &b[0];
        if w > max_w {
            max_w = w;
        }
        let h = &b[3] - &b[1];
        if h > max_h {
            max_h = h;
        }
        let inner: Vec<[Q; 2]> = s
            .connections
            .nets_of
            .range((k, 0)..(k + 1, 0))
            .filter_map(|(&(_, pin), _)| s.pin_at(origins, &g.orient, k, pin))
            .filter(|p| b[0] < p[0] && p[0] < b[2] && b[1] < p[1] && p[1] < b[3])
            .collect();
        bodies.push((b, inner));
    }
    bodies.sort_by(|a, b| a.0[0].cmp(&b.0[0]));
    let mut by_y: Vec<usize> = (0..bodies.len()).collect();
    by_y.sort_by(|&a, &b| bodies[a].0[1].cmp(&bodies[b].0[1]));
    let mut count = 0;
    for &(lo_x, hi_x, p, q) in &segments {
        if s.language04 && !crate::budget::permit(crate::budget::Step::Structure, 1) {
            return count;
        }
        if p[1] == q[1] {
            let y = &p[1];
            let cutoff = y - &max_h;
            let start = by_y.partition_point(|&idx| bodies[idx].0[1] <= cutoff);
            for &idx in &by_y[start..] {
                let (b, inner) = &bodies[idx];
                if &b[1] >= y {
                    break;
                }
                if y < &b[3] && lo_x < &b[2] && &b[0] < hi_x && !inner.iter().any(|x| x == p || x == q) {
                    count += 1;
                }
            }
        } else if p[0] == q[0] {
            let x = &p[0];
            let (lo_y, hi_y) = span(p, q, 1);
            let cutoff = x - &max_w;
            let start = bodies.partition_point(|(b, _)| b[0] <= cutoff);
            for (b, inner) in &bodies[start..] {
                if &b[0] >= x {
                    break;
                }
                if x < &b[2] && lo_y < &b[3] && &b[1] < hi_y && !inner.iter().any(|pt| pt == p || pt == q) {
                    count += 1;
                }
            }
        } else {
            let cutoff = lo_x - &max_w;
            let start = bodies.partition_point(|(b, _)| b[0] <= cutoff);
            for (b, inner) in &bodies[start..] {
                if &b[0] >= hi_x {
                    break;
                }
                if through(b, p, q) && !inner.iter().any(|x| x == p || x == q) {
                    count += 1;
                }
            }
        }
    }
    count
}

/// Score the placed drawing, preserving the released scoring path for old inputs.
pub(crate) fn measured_layers(
    problem: &LevelProblem,
    s: &Structure,
    placed: &crate::coords::Placed,
    routed: Option<&Routed>,
) -> Vec<Q> {
    measured_layers_with_joins(problem, s, placed, routed).0
}

/// Score the placed drawing and return the total false-join count (`misleading + wire_over_symbol`)
/// computed during measurement so callers do not recompute both sweeps.
pub(crate) fn measured_layers_with_joins(
    problem: &LevelProblem,
    s: &Structure,
    placed: &crate::coords::Placed,
    routed: Option<&Routed>,
) -> (Vec<Q>, usize) {
    if !s.language04 {
        return (layers(s, &placed.origins, &placed.geometry, routed), 0);
    }
    if crate::budget::stopped() {
        return (vec![int(i64::MAX); s.active.layers.len()], 0);
    }
    let written;
    let wires = match routed {
        Some(w) => w,
        None => {
            // Callers must validate written paths before measuring a candidate.
            written =
                drawn(problem, s, &placed.geometry, &Routing::default()).expect("candidate written paths validated");
            &written
        }
    };
    let annotation_overlaps = crate::annotation::overlaps(problem, s, &placed.geometry, &placed.origins)
        .expect("candidate annotation bounds validated");
    let crowding_count = crowding(s, &placed.origins, &placed.geometry.orient, &placed.dropped)
        + if crate::budget::stopped() { 0 } else { texts_on_texts(problem, s, &placed.geometry, &placed.origins) };
    let misleading_count =
        if crate::budget::stopped() { 0 } else { misleading(problem, s, &placed.origins, &placed.geometry, wires) };
    let over_symbol_count = if crate::budget::stopped() {
        0
    } else {
        wire_over_symbol(problem, s, &placed.origins, &placed.geometry, wires)
    };
    let drawing = Drawing {
        overlaps: placed.overlaps.len() + annotation_overlaps,
        crowding: crowding_count,
        misleading: misleading_count,
        wire_over_symbol: over_symbol_count,
    };
    let joins = misleading_count + over_symbol_count;
    if crate::budget::stopped() {
        return (vec![int(i64::MAX); s.active.layers.len()], joins);
    }
    let view = View { s, at: &placed.origins, orient: &placed.geometry.orient };
    (s.active.score_drawing(&view, routed, &drawing), joins)
}

/// What crowds a placed candidate, in the order of candidates after the symbols that overlap and
/// before everything else (review of phase 2 of the quality review): each gap between neighbours
/// in a row that the facts kept left out of it (`RelKind::Gap`, of `dropped`, the relations its
/// resolution dropped), as its neighbours may then lie on each other's texts; and each text drawn
/// over another symbol ([`texts_over`]). A DISTRIBUTE whose members a candidate puts in another
/// order drops such gaps, its even steps then as short as the facts allow.
pub(crate) fn crowding(s: &Structure, origins: &[[Q; 2]], ori: &[Orient], dropped: &[RelKind]) -> usize {
    dropped.iter().filter(|k| **k == RelKind::Gap).count() + texts_over(s, origins, ori)
}

/// The pairs of texts of two objects drawn over each other with some area, as a reader sees one
/// text written over another (RNL7012, 13.3), each pair counted once, which the objective
/// `crowding` of a 0.4 level adds to [`crowding`]: every text an object has
/// (`Structure::text_offsets_each`: each text its symbol places, its pins' labels, its own text),
/// and the level's annotations, each once. Each text is its own box, as `rnl check` measures them
/// (`rnl_render::clearance_box`), not the one box of a symbol's texts that the solver keeps clear
/// of its neighbours: that box can meet another object's text in the gap between two of its texts,
/// and a pair of its texts can each meet another's, which a reader sees as two. A text is the object's it is attached to, or that of the symbol
/// it is drawn in; the texts of one object are left out, and so are two annotations over each
/// other, which the overlaps count already (`annotation::collisions`). A stub's texts and its
/// host's are counted as `rnl check` counts them. What the solution leaves free is not drawn, and
/// an annotation whose box cannot be read counts nothing here, its error being the candidate's.
pub(crate) fn texts_on_texts(problem: &LevelProblem, s: &Structure, geometry: &Geometry, origins: &[[Q; 2]]) -> usize {
    use rnl_runtime::problem::{Filler, Position};
    let owner = |k: usize| match (&problem.objects[k].text, &problem.objects[k].position) {
        (
            Some(rnl_runtime::problem::TextInfo {
                attach: Filler::Object(o) | Filler::Terminal { object: o, .. } | Filler::Pin { object: o, .. },
                ..
            }),
            _,
        ) => *o,
        (_, Position::InSymbol { owner, .. }) => *owner,
        _ => crate::annotation::attachment_owner(problem, k).unwrap_or(k),
    };
    let drawn = |k: usize| !s.objects.get(k).is_none_or(|o| o.left_free);
    // each text with its owner and whether it is an annotation's
    let mut texts: Vec<(usize, bool, [Q; 4])> = Vec::new();
    for k in (0..s.objects.len()).filter(|&k| drawn(k) && !s.annotation_views.contains_key(&k)) {
        let Some(at) = origins.get(k) else { continue };
        let placed = |b: &[Q; 4]| [&at[0] + &b[0], &at[1] + &b[1], &at[0] + &b[2], &at[1] + &b[3]];
        texts.extend(s.text_offsets_each(problem, geometry, k).iter().map(|b| (owner(k), false, placed(b))));
    }
    for (object, b) in crate::annotation::bounds(problem, geometry).unwrap_or_default() {
        if drawn(object) {
            texts.push((owner(object), true, b));
        }
    }
    // a stub's texts and its host's count as any two objects' do, as `rnl check` counts them
    // (RNL7012): a reader sees one written over the other all the same
    let apart = |a: usize, b: usize| a != b;
    // by their left edges, so that the texts a text can meet are those after it that begin
    // before it ends
    texts.sort_by(|a, b| a.2[0].cmp(&b.2[0]));
    let mut count = 0;
    for (i, (a, note_a, ta)) in texts.iter().enumerate() {
        if s.language04 && !crate::budget::permit(crate::budget::Step::Structure, 1) {
            return count;
        }
        count += texts[i + 1..]
            .iter()
            .take_while(|(_, _, tb)| tb[0] < ta[2])
            .filter(|(b, note_b, tb)| !(*note_a && *note_b) && apart(*a, *b) && meet(ta, tb))
            .count();
    }
    count
}

/// The texts drawn over the box of another symbol, with some area (13.3): for each object drawn
/// with texts of its symbol, the box of those texts, as the solver keeps them clear of its
/// neighbours (`Structure::labels`), and of each text that offsets place from its origin
/// (`Structure::offset_labels`), against the box of every symbol drawn (`crate::coords::solid`)
/// but its own, a stub that hangs from it and its host when it is a stub, each pair of a box of
/// texts and a symbol counted once. What the solution leaves free is not drawn, and counts
/// neither way. A known gap of the measure: a stub's own texts drawn over its host's body, such
/// as the `vdd` of a `$SUPPLY_STUB` turned MX, are not counted, as the pair of the stub and its
/// host is left out whole (review of the fix of phase 2: 5 of 20 levels of a transistor sweep).
pub(crate) fn texts_over(s: &Structure, origins: &[[Q; 2]], ori: &[Orient]) -> usize {
    let mut bodies: Vec<(usize, [Q; 4])> =
        (0..s.objects.len()).filter(|&k| solid(s, k)).filter_map(|k| Some((k, s.box_at(origins, ori, k)?))).collect();
    if bodies.is_empty() {
        return 0;
    }
    let mut max_w = Q::zero();
    for (_, b) in &bodies {
        let w = &b[2] - &b[0];
        if w > max_w {
            max_w = w;
        }
    }
    bodies.sort_by(|a, b| a.1[0].cmp(&b.1[0]));
    let host = |k: usize| s.objects[k].stub.as_ref().map(|stub| stub.host.0);
    let owners: BTreeSet<usize> = s.labels.keys().chain(s.offset_labels.keys()).copied().collect();
    let mut count = 0;
    for k in owners.into_iter().filter(|&k| !s.objects[k].left_free) {
        if s.language04 && !crate::budget::permit(crate::budget::Step::Structure, 1) {
            return count;
        }
        let (Some(at), Some(&o)) = (origins.get(k), ori.get(k)) else { continue };
        let placed = |b: &[Q; 4]| [&at[0] + &b[0], &at[1] + &b[1], &at[0] + &b[2], &at[1] + &b[3]];
        let texts: Vec<[Q; 4]> = s
            .label_offset(k, o)
            .into_iter()
            .chain(s.offset_labels.get(&k).into_iter().flatten().cloned())
            .map(|b| placed(&b))
            .collect();
        let hk = host(k);
        for t in &texts {
            let cutoff = &t[0] - &max_w;
            let start = bodies.partition_point(|(_, b)| b[0] <= cutoff);
            for (j, body) in &bodies[start..] {
                if body[0] >= t[2] {
                    break;
                }
                if *j == k || host(*j) == Some(k) || hk == Some(*j) {
                    continue;
                }
                if over(t, body) {
                    count += 1;
                }
            }
        }
    }
    count
}

/// Whether a text's box lies over a symbol's body: the two meet, and on each axis they overlap by
/// more than a quarter of a unit, or by all of the narrower of the two. A text that only grazes the
/// body, as a label beside a pin does where its box and the lead's end share a sliver, reads clear
/// of it, and `rnl check` names no text over a symbol; a small text inside a body, or a body as thin
/// as a line, as a net label's, across a text, lies over it.
fn over(text: &[Q; 4], body: &[Q; 4]) -> bool {
    let graze = crate::rational::frac(1, 4);
    let depth =
        |axis: usize| text[axis + 2].clone().min(body[axis + 2].clone()) - text[axis].clone().max(body[axis].clone());
    let narrower = |axis: usize| (&text[axis + 2] - &text[axis]).min(&body[axis + 2] - &body[axis]);
    let covers = |axis: usize| depth(axis) > graze || depth(axis) >= narrower(axis);
    meet(text, body) && covers(0) && covers(1)
}

/// Whether two boxes overlap with some area.
fn meet(a: &[Q; 4], b: &[Q; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// `(p - o) x (q - o)`: 0 when the three points are on one line.
fn cross(o: &[Q; 2], p: &[Q; 2], q: &[Q; 2]) -> Q {
    (&p[0] - &o[0]) * (&q[1] - &o[1]) - (&p[1] - &o[1]) * (&q[0] - &o[0])
}

/// The least and the greatest coordinate of two points on an axis.
fn span<'a>(a: &'a [Q; 2], b: &'a [Q; 2], i: usize) -> (&'a Q, &'a Q) {
    if a[i] <= b[i] {
        (&a[i], &b[i])
    } else {
        (&b[i], &a[i])
    }
}

/// Whether `p` is on the segment from `a` to `b`, its ends included.
fn on_segment(p: &[Q; 2], a: &[Q; 2], b: &[Q; 2]) -> bool {
    let within = |i: usize| {
        let (lo, hi) = span(a, b, i);
        *lo <= p[i] && p[i] <= *hi
    };
    within(0) && within(1) && cross(a, b, p).is_zero()
}

/// Whether two segments touch, as a reader takes for a connection: an end of one is on the other.
/// That covers two segments on one line that share a point or a stretch, and leaves out two that
/// cross, meeting inside both. Segments whose boxes are apart are told at once.
fn touch(a: &[Q; 2], b: &[Q; 2], c: &[Q; 2], d: &[Q; 2]) -> bool {
    let apart = |i: usize| {
        let ((lo1, hi1), (lo2, hi2)) = (span(a, b, i), span(c, d, i));
        hi1 < lo2 || hi2 < lo1
    };
    if apart(0) || apart(1) {
        return false;
    }
    on_segment(c, a, b) || on_segment(d, a, b) || on_segment(a, c, d) || on_segment(b, c, d)
}

/// Whether the segment from `a` to `b` runs through the inside of a box, its edge left out, over
/// some length: the parameters along it at which it is strictly inside the box's range on each
/// axis make an interval that is not empty.
pub(crate) fn through(bx: &[Q; 4], a: &[Q; 2], b: &[Q; 2]) -> bool {
    for i in 0..2 {
        let (lo, hi) = span(a, b, i);
        if *hi <= bx[i] || bx[i + 2] <= *lo {
            return false;
        }
    }
    let (mut lo, mut hi) = (Q::zero(), Q::one());
    for axis in 0..2 {
        let (min, max) = (&bx[axis], &bx[axis + 2]);
        let d = &b[axis] - &a[axis];
        if d.is_zero() {
            if !(*min < a[axis] && a[axis] < *max) {
                return false;
            }
            continue;
        }
        let (t0, t1) = ((min - &a[axis]) / &d, (max - &a[axis]) / &d);
        let (t0, t1) = if t0 <= t1 { (t0, t1) } else { (t1, t0) };
        lo = lo.max(t0);
        hi = hi.min(t1);
    }
    lo < hi
}

/// The order of some candidates, best first (see the module): the fewest overlaps, then the least
/// crowding, then the fewest places where the wires mislead, then the fewest joins left undone,
/// then the layers within their tolerances, then the code.
pub(crate) fn order(active: &Active, entries: &[Entry]) -> Vec<usize> {
    let valid: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter_map(|(i, e)| (e.written_path_error.is_none() && e.annotation_error.is_none()).then_some(i))
        .collect();
    if valid.len() != entries.len() {
        let mut result = if valid.is_empty() {
            Vec::new()
        } else {
            let subset: Vec<Entry> = valid.iter().map(|&i| entries[i].clone()).collect();
            order(active, &subset).into_iter().map(|i| valid[i]).collect()
        };
        result.extend(
            (0..entries.len())
                .filter(|&i| entries[i].written_path_error.is_some() || entries[i].annotation_error.is_some()),
        );
        return result;
    }
    if active.configured_only {
        // the false joins first (`Entry::misleading`, [`false_joins`]), then the layers configured
        let mut joins: Vec<usize> = entries.iter().map(|e| e.misleading).collect();
        joins.sort_unstable();
        joins.dedup();
        let mut out = Vec::with_capacity(entries.len());
        for j in joins {
            let members: Vec<usize> = (0..entries.len()).filter(|&i| entries[i].misleading == j).collect();
            let refs: Vec<_> =
                members.iter().map(|&i| (entries[i].layers.as_slice(), entries[i].code.as_slice())).collect();
            out.extend(active.rank(&refs).into_iter().map(|k| members[k]));
        }
        return out;
    }
    let key = |e: &Entry| (e.overlaps, e.crowding, e.misleading, e.joins_left);
    let mut keys: Vec<(usize, usize, usize, usize)> = entries.iter().map(key).collect();
    keys.sort_unstable();
    keys.dedup();
    let mut out = Vec::with_capacity(entries.len());
    for k in keys {
        let members: Vec<usize> = (0..entries.len()).filter(|&i| key(&entries[i]) == k).collect();
        let refs: Vec<(&[Q], &[u32])> =
            members.iter().map(|&i| (entries[i].layers.as_slice(), entries[i].code.as_slice())).collect();
        out.extend(active.rank(&refs).into_iter().map(|j| members[j]));
    }
    out
}

/// How much trouble each object is in on these wires, as a rank: 0 for none, more for more. An
/// object's trouble is what the wires of its nets have of the objectives in force that look at
/// wires, compared in the order of those objectives, so that it follows the order the options set:
/// the wires through symbols, the crossings, the turns and the length, each summed over its nets.
pub(crate) fn trouble(s: &Structure, origins: &[[Q; 2]], ori: &[Orient], wires: &Routed) -> Vec<u64> {
    use crate::objectives::Objective;
    let order: Vec<Objective> = s
        .active
        .in_order()
        .into_iter()
        .filter(|o| {
            matches!(o, Objective::WireOverSymbol | Objective::Crossings | Objective::Turns | Objective::WireLength)
        })
        .collect();
    let drawn = &s.connections.drawn;
    let name = |d: usize| drawn.get(d).map_or("", |e| e.net.as_str());
    // what each net comes to
    let mut by_net: BTreeMap<&str, Vec<Q>> = BTreeMap::new();
    let segments: Vec<(&str, &[Q; 2], &[Q; 2])> = wires
        .paths
        .iter()
        .flat_map(|(d, path)| path.windows(2).map(move |w| (name(*d), &w[0], &w[1])))
        .filter(|(_, a, b)| a != b)
        .collect();
    let bodies: Vec<[Q; 4]> =
        (0..s.objects.len()).filter(|&k| solid(s, k)).filter_map(|k| s.box_at(origins, ori, k)).collect();
    for (d, path) in &wires.paths {
        let own: Vec<(&[Q; 2], &[Q; 2])> = path.windows(2).map(|w| (&w[0], &w[1])).filter(|(a, b)| a != b).collect();
        let values: Vec<Q> = order
            .iter()
            .map(|o| match o {
                Objective::WireOverSymbol => {
                    int(own.iter().filter(|(a, b)| bodies.iter().any(|x| through(x, a, b))).count() as i64)
                }
                Objective::Crossings => {
                    let cross = |(a, b): &(&[Q; 2], &[Q; 2])| {
                        segments.iter().filter(|(net, p, q)| *net != name(*d) && crosses(a, b, p, q)).count()
                    };
                    int(own.iter().map(cross).sum::<usize>() as i64)
                }
                Objective::Turns => int(crate::objectives::bends(path) as i64),
                _ => own.iter().map(|(a, b)| (&a[0] - &b[0]).abs() + (&a[1] - &b[1]).abs()).sum(),
            })
            .collect();
        let entry = by_net.entry(name(*d)).or_insert_with(|| vec![Q::zero(); order.len()]);
        for (e, v) in entry.iter_mut().zip(values) {
            *e += v;
        }
    }
    // what each object's nets come to
    let mut of_object: Vec<Vec<Q>> = vec![vec![Q::zero(); order.len()]; s.objects.len()];
    for (&(k, _), nets) in &s.connections.nets_of {
        for &i in nets {
            let Some(values) = s.connections.nets.get(i).and_then(|n| by_net.get(n.name.as_str())) else { continue };
            for (e, v) in of_object[k].iter_mut().zip(values) {
                *e += v;
            }
        }
    }
    let mut sorted = of_object.clone();
    sorted.sort();
    sorted.dedup();
    of_object.iter().map(|v| sorted.binary_search(v).unwrap_or(0) as u64).collect()
}

/// Whether two segments cross, meeting inside both.
fn crosses(a: &[Q; 2], b: &[Q; 2], c: &[Q; 2], d: &[Q; 2]) -> bool {
    let inside = |p: &Q, lo: &Q, hi: &Q| lo < p && p < hi;
    let (x1, x2) = span(a, b, 0);
    let (y1, y2) = span(a, b, 1);
    let (u1, u2) = span(c, d, 0);
    let (v1, v2) = span(c, d, 1);
    (y1 == y2 && u1 == u2 && inside(u1, x1, x2) && inside(y1, v1, v2))
        || (x1 == x2 && v1 == v2 && inside(v1, y1, y2) && inside(x1, u1, u2))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objectives::Inputs;
    use crate::rational::int;
    use crate::{Layer, Objectives};

    fn entry(overlaps: usize, joins_left: usize, layers: &[i64], code: u32) -> Entry {
        Entry {
            written_path_error: None,
            annotation_error: None,
            overlaps,
            crowding: 0,
            misleading: 0,
            joins_left,
            layers: layers.iter().map(|v| int(*v)).collect(),
            code: vec![code],
        }
    }

    #[test]
    fn unevaluable_written_path_never_outranks_valid_candidate() {
        let active = Active::new(&Objectives::none(), &Inputs::default());
        let mut invalid = entry(0, 0, &[], 0);
        invalid.written_path_error = Some(3);
        let valid = entry(10, 10, &[], 1);
        assert_eq!(order(&active, &[invalid.clone(), valid]), vec![1, 0]);
        assert_eq!(order(&active, &[invalid]), vec![0]);
    }

    #[test]
    fn overlaps_then_joins_left_then_the_layers_then_the_code() {
        let active = Active::new(
            &Objectives { layers: vec![Layer::single("area"), Layer::single("aspect")] },
            &Inputs::default(),
        );
        let entries = [
            entry(1, 0, &[0, 0], 0),
            entry(0, 2, &[0, 0], 1),
            entry(0, 0, &[5, 0], 2),
            entry(0, 0, &[3, 9], 3),
            entry(0, 0, &[3, 1], 5),
            entry(0, 0, &[3, 1], 4),
            entry(0, 1, &[0, 0], 6),
        ];
        assert_eq!(order(&active, &entries), vec![5, 4, 3, 2, 6, 1, 0]);
    }

    fn pt(x: i64, y: i64) -> [Q; 2] {
        [int(x), int(y)]
    }

    #[test]
    fn what_misleads_ranks_after_the_overlaps_and_before_the_joins_left() {
        let active = Active::new(&Objectives { layers: vec![Layer::single("area")] }, &Inputs::default());
        let mut entries = [entry(0, 0, &[5], 0), entry(0, 0, &[1], 1), entry(1, 0, &[0], 2), entry(0, 1, &[0], 3)];
        entries[1].misleading = 2;
        entries[0].misleading = 1;
        // the overlaps first, then what misleads, then the joins left, then the layers
        assert_eq!(order(&active, &entries), vec![3, 0, 1, 2]);
    }

    /// What crowds the drawing ranks after the overlaps and before what misleads (review of phase
    /// 2 of the quality review): a candidate that left a gap out, or draws a text over a symbol,
    /// comes after one that did not, whatever its wires and its layers.
    #[test]
    fn what_crowds_ranks_after_the_overlaps_and_before_what_misleads() {
        let active = Active::new(&Objectives { layers: vec![Layer::single("area")] }, &Inputs::default());
        let mut entries = [
            entry(0, 0, &[1], 0),
            entry(0, 1, &[9], 1),
            entry(1, 0, &[0], 2),
            entry(0, 0, &[0], 3),
            entry(0, 0, &[2], 4),
        ];
        entries[0].crowding = 1;
        entries[3].crowding = 2;
        entries[1].misleading = 3;
        // 4 and 1 crowd nothing, 1 misleading more; then 0, then 3, crowding more; 2 overlaps
        assert_eq!(order(&active, &entries), vec![4, 1, 0, 3, 2]);
    }

    #[test]
    fn segments_touch_at_an_end_or_along_a_line_and_not_where_they_cross() {
        // along one line: a stretch shared, an end on the other, ends that meet, apart
        assert!(touch(&pt(0, 0), &pt(4, 0), &pt(2, 0), &pt(6, 0)));
        assert!(touch(&pt(0, 0), &pt(4, 0), &pt(4, 0), &pt(6, 0)));
        assert!(!touch(&pt(0, 0), &pt(4, 0), &pt(5, 0), &pt(6, 0)));
        // a T: the end of one inside the other; a bend on the other
        assert!(touch(&pt(0, 0), &pt(4, 0), &pt(2, 0), &pt(2, 3)));
        assert!(touch(&pt(0, 0), &pt(4, 0), &pt(2, -3), &pt(2, 0)));
        // a crossing, inside both: the objective crossings, not a touch; parallel lines apart
        assert!(!touch(&pt(0, 0), &pt(4, 0), &pt(2, -3), &pt(2, 3)));
        assert!(!touch(&pt(0, 0), &pt(4, 0), &pt(0, 1), &pt(4, 1)));
        // oblique: an end on it, and a crossing
        assert!(touch(&pt(0, 0), &pt(4, 4), &pt(2, 2), &pt(5, 0)));
        assert!(!touch(&pt(0, 0), &pt(4, 4), &pt(0, 4), &pt(4, 0)));
        assert!(on_segment(&pt(2, 2), &pt(0, 0), &pt(4, 4)) && !on_segment(&pt(5, 5), &pt(0, 0), &pt(4, 4)));
    }

    /// The one level of a netlist given as text, as a solver reads it, and its structure.
    fn level(text: &str) -> (LevelProblem, Structure) {
        let files = rnl_runtime::source::MemoryProvider::new().with("t.sp", text);
        let mut ps = rnl_view::interpret("t.sp", None, &files, &rnl_runtime::Options::solver()).unwrap().problems;
        assert_eq!(ps.len(), 1);
        let p = ps.remove(0);
        let options = crate::SolverOptions::without_time_limit();
        let resolved = crate::resolve(&p, &options);
        let mut work = resolved.work;
        let s = crate::structure::analyse(&p, &resolved, &options, crate::options::CAPS, &mut work);
        (p, s)
    }

    /// Every object where the PLACEs and the coordinates of the file put it, turned R0; the others
    /// at the origin.
    fn as_written(p: &LevelProblem) -> Geometry {
        use rnl_runtime::problem::{Position, Slot};
        let mut g = Geometry::new(p.objects.len());
        for (k, o) in p.objects.iter().enumerate() {
            if let Position::Own { x: Slot::Fixed { value: x, .. }, y: Slot::Fixed { value: y, .. } } = &o.position {
                g.origin[k] = [crate::rational::from_f64(*x).unwrap(), crate::rational::from_f64(*y).unwrap()];
            }
        }
        g
    }

    /// The places where wires mislead, counted on a layout drawn by hand, each case apart from the
    /// others so that the count of each is known: the wire written of `a` runs over the pin of R1
    /// on `c`, which the ROUTE draws; the bus `Q<1:0>` meets the wire of `Q<1>`, one of its nets,
    /// which does not count, and the wire of `d`, which does; the wire written of `b`, a net that
    /// a ROUTE asks for, is of the ROUTE's net (`drawn`), so that it meets a wire routed for `b`
    /// without counting, and the wire of `e`, written first so that it has the index of the ROUTE
    /// of `b` among the wires written, with.
    #[test]
    fn wires_written_mislead_over_pins_of_other_nets_and_where_they_meet_one() {
        let (p, s) = level(
            "* t\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-spice\", version=\"0.4\") }\n\
             R1 c z1 1k\nR2 c z2 1k\nR3 b z3 1k\nR4 b z4 1k\nR5 Q<1> z5 1k\nR6 Q<0> z6 1k\nR7 d z7 1k\nR8 e z8 1k\n\
             R9 a z9 1k\n* @RNL {\n\
             *   #R1 @PLACE(10, -2); #R2 @PLACE(100, -40); #R3 @PLACE(110, -40); #R4 @PLACE(120, -40);\n\
             *   #R5 @PLACE(130, -40); #R6 @PLACE(140, -40); #R7 @PLACE(150, -40); #R8 @PLACE(160, -40);\n\
             *   #R9 @PLACE(170, -40);\n\
             *   {&b &c} @ROUTE-NET;\n\
             *   &e @WIRE {(55, 20) (55, 15)};\n\
             *   &a @WIRE {(5, 0) (15, 0)};\n\
             *   &Q<1:0> @WIRE {(30, 0) (40, 0)};\n\
             *   &Q<1> @WIRE {(40, 0) (40, 5)};\n\
             *   &d @WIRE {(35, 0) (35, -5)};\n\
             *   &b @WIRE {(50, 20) (60, 20)}\n* }\n.end\n",
        );
        let g = as_written(&p);
        let origins = s.origins(&p, &g);
        let nets: Vec<String> = p.wires.iter().map(|w| w.nets.join(",")).collect();
        assert_eq!(nets, ["e", "a", "Q<1>,Q<0>", "Q<1>", "d", "b"]);
        let route_b = s.connections.drawn.iter().position(|d| d.routed && d.net == "b").unwrap();
        assert_eq!(route_b, 0);
        let written = drawn(&p, &s, &g, &Routing::default()).unwrap();
        assert_eq!(written.paths.len(), p.wires.len());
        // the wire written of b is of the ROUTE's net, the others their own
        assert_eq!(written.paths[5].0, route_b);
        assert_eq!(written.paths[0].0, s.connections.drawn.len() - p.wires.len());
        // the pin of R1 that the wire of a runs over, on c
        let r1 = p.objects.iter().position(|o| o.label == "#R1").unwrap();
        assert_eq!(s.pin_at(&origins, &g.orient, r1, 0), Some(pt(10, 0)));
        let routed_b = (route_b, vec![pt(60, 20), pt(60, 25)]);
        let count = |wires: &[usize], routed: bool| {
            let mut paths: Vec<(usize, Vec<[Q; 2]>)> = wires.iter().map(|&w| written.paths[w].clone()).collect();
            if routed {
                paths.push(routed_b.clone());
            }
            misleading(&p, &s, &origins, &g, &Routed { paths })
        };
        assert_eq!(count(&[1], false), 1, "the pin of R1 on the wire of a");
        assert_eq!(count(&[2, 3], false), 0, "a bus and a wire of one of its nets");
        assert_eq!(count(&[2, 3, 4], false), 1, "and a wire of another net");
        assert_eq!(count(&[5], true), 0, "a wire written and one routed of the ROUTE's net");
        assert_eq!(count(&[5, 0], true), 1, "and a wire of another net");
        assert_eq!(count(&[0, 1, 2, 3, 4, 5], true), 3);
    }

    #[test]
    fn a_segment_runs_through_a_box_only_inside_it() {
        let b = [int(0), int(0), int(4), int(2)];
        // across, and along the middle; in from the edge to the inside
        assert!(through(&b, &pt(-1, 1), &pt(5, 1)));
        assert!(through(&b, &pt(2, -3), &pt(2, 1)));
        // along an edge, up to an edge, past a corner, outside
        assert!(!through(&b, &pt(-1, 2), &pt(5, 2)));
        assert!(!through(&b, &pt(-3, 1), &pt(0, 1)));
        assert!(!through(&b, &pt(-1, 1), &pt(1, -1)));
        assert!(!through(&b, &pt(5, 0), &pt(5, 2)));
        // oblique, through the inside and only touching a corner
        assert!(through(&b, &pt(-1, -1), &pt(5, 3)));
        assert!(!through(&b, &pt(3, 3), &pt(5, 1)));
    }

    /// Within a layer's tolerance the next layer decides, and an objective that is off breaks no
    /// tie: with no objective at all, the code alone orders candidates equal in the counts.
    #[test]
    fn tolerances_and_objectives_off() {
        let active = Active::new(
            &Objectives {
                layers: vec![Layer { items: vec![("area".to_string(), 1)], tolerance: 2.0 }, Layer::single("aspect")],
            },
            &Inputs::default(),
        );
        let entries = [entry(0, 0, &[1, 7], 0), entry(0, 0, &[2, 3], 1), entry(0, 0, &[4, 0], 2)];
        assert_eq!(order(&active, &entries), vec![1, 0, 2]);
        let none = Active::new(&Objectives::none(), &Inputs::default());
        let entries = [entry(0, 0, &[], 3), entry(0, 0, &[], 1), entry(0, 1, &[], 0), entry(0, 0, &[], 2)];
        assert_eq!(order(&none, &entries), vec![1, 3, 0, 2]);
    }

    #[test]
    fn a_text_lies_over_a_thin_body_or_a_body_it_is_small_inside_and_not_over_one_it_grazes() {
        let b = |x0: i64, y0: i64, x1: i64, y1: i64, d: i64| [frac(x0, d), frac(y0, d), frac(x1, d), frac(y1, d)];
        use crate::rational::frac;
        // a body as thin as a line, as a net label's, across a text
        assert!(over(&b(-10, -5, 10, 5, 10), &b(-1, 0, 0, 0, 1)));
        // a symbol 0.2 high across a text
        assert!(over(&b(-10, -5, 10, 5, 10), &b(-20, -1, 20, 1, 10)));
        // a text 0.24 high inside a body
        assert!(over(&b(-5, -12, 5, 12, 100), &b(-1, -2, 1, 2, 1)));
        // a text that a body only grazes, by a sliver on one axis, is clear of it
        assert!(!over(&b(0, 0, 20, 10, 10), &b(-10, -10, 1, 20, 10)));
        // nor does a text beside a body, touching it
        assert!(!over(&b(0, 0, 10, 10, 10), &b(-10, 0, 0, 10, 10)));
    }
}
