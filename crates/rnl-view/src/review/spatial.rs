//! Match strokes to a level's real hit geometry. Proximity never changes the authored anchor.
use super::geometry::*;
use super::{key, Selection};
use crate::hints::{meet, Grid, Shape};
use crate::{Comment, Document, Hit, Level, Object};
use rnl_runtime::model::quoted;
use serde_json::{json, Value};
use std::collections::BTreeMap;

const NEAR: f64 = 3.;
const LIMIT: usize = 5;
const TOUCH: f64 = 1e-6;

pub(super) fn reference(o: &Object) -> String {
    match o.kind {
        "instance" => format!("#{}", quoted(&o.name)),
        "net" => format!("&{}", quoted(&o.name)),
        "pin" => o.pin.as_ref().and_then(|p| p.reference.clone()).unwrap_or_else(|| o.name.clone()),
        _ => o.name.clone(),
    }
}

pub(super) fn scene(p: Point, scale: f64) -> Point {
    [p[0] / scale, -p[1] / scale]
}

fn to_segment(p: Point, a: Point, b: Point) -> f64 {
    distance(p, closest(p, a, b))
}

pub(super) fn closest(p: Point, a: Point, b: Point) -> Point {
    let (x, y) = (b[0] - a[0], b[1] - a[1]);
    if x == 0. && y == 0. {
        return a;
    }
    let t = (((p[0] - a[0]) * x + (p[1] - a[1]) * y) / (x * x + y * y)).clamp(0., 1.);
    [a[0] + x * t, a[1] + y * t]
}

fn separation(a: Point, b: Point, c: Point, d: Point) -> f64 {
    if meet(a.into(), b.into(), c.into(), d.into()) {
        return 0.;
    }
    to_segment(a, c, d).min(to_segment(b, c, d)).min(to_segment(c, a, b)).min(to_segment(d, a, b))
}

fn inside(p: Point, polygon: &[Point]) -> bool {
    let mut odd = false;
    for pair in polygon.windows(2) {
        let [x, y] = pair[0];
        let [u, v] = pair[1];
        if (y > p[1]) != (v > p[1]) && p[0] < (u - x) * (p[1] - y) / (v - y) + x {
            odd = !odd;
        }
    }
    odd
}

struct Part<'a> {
    hit: &'a Hit,
    a: Point,
    b: Point,
    bounds: Bounds,
}

impl Part<'_> {
    fn relation(&self, path: &[Point]) -> (usize, f64) {
        let mut d = f64::INFINITY;
        let ring = corners(self.bounds);
        let segment = [self.a, self.b];
        let outline = if self.hit.kind == "box" { &ring[..] } else { &segment[..] };
        let [l, b, r, t] = self.bounds;
        for (k, &a) in path.iter().enumerate() {
            if self.hit.kind == "box" && a[0] >= l && a[0] <= r && a[1] >= b && a[1] <= t {
                return (0, 0.);
            }
            let end = path.get(k + 1).copied().unwrap_or(a);
            for edge in outline.windows(2) {
                d = d.min(separation(a, end, edge[0], edge[1]));
                if d <= TOUCH {
                    return (0, 0.);
                }
            }
        }
        if path.len() >= 4 && path.first() == path.last() && inside(self.a, path) {
            (1, d)
        } else {
            (2, d)
        }
    }
}

struct Index<'a> {
    parts: Vec<Part<'a>>,
    grid: Grid,
}

impl<'a> Index<'a> {
    fn new(level: &'a Level) -> Self {
        let mut parts = Vec::new();
        for hit in &level.hits {
            let at = |p| scene(p, level.scale);
            let mut add = |a, b| parts.push(Part { hit, a, b, bounds: extent([a, b]).unwrap() });
            match hit.kind {
                "pin" => add(at(hit.points[0]), at(hit.points[0])),
                "box" => add(at(hit.points[0]), at(hit.points[1])),
                "wire" => {
                    for pair in hit.points.windows(2) {
                        add(at(pair[0]), at(pair[1]));
                    }
                }
                _ => {}
            }
        }
        let grid = Grid::of(&parts.iter().map(|p| Shape::Box(p.bounds)).collect::<Vec<_>>());
        Self { parts, grid }
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
enum Rank {
    Direct,
    Role,
}

struct Match {
    relation: usize,
    distance: f64,
    kind: &'static str,
    evidence: String,
    rank: Rank,
}

fn about(doc: &Document, index: &Index<'_>, c: &Comment, k: usize, thread: usize) -> Value {
    let mut found = BTreeMap::<String, Match>::new();
    let mut length = 0.;
    // Do not let coincident wires multiplied by a large sketch monopolize a Worker.
    let mut budget = 4_000_000usize;
    let mut partial = false;
    for mark in &c.marks {
        paths(mark, c.origin.unwrap_or_default(), |path| {
            length += path.windows(2).map(|p| distance(p[0], p[1])).sum::<f64>();
            if c.origin.is_none() || partial {
                return;
            }
            let Some(bounds) = extent(path.iter().copied()) else { return };
            for i in index.grid.near(Shape::Box(grow(bounds, NEAR))) {
                let part = &index.parts[i];
                let Some(left) = budget.checked_sub(path.len()) else {
                    partial = true;
                    break;
                };
                budget = left;
                let (relation, d) = part.relation(path);
                if relation == 2 && d > NEAR {
                    continue;
                }
                let hit = part.hit;
                let mut add = |name: String, kind, rank, evidence: String| {
                    let score = (relation, rank, d);
                    if found.get(&name).is_none_or(|prev| score < (prev.relation, prev.rank, prev.distance)) {
                        found.insert(name, Match { relation, distance: d, kind, evidence, rank });
                    }
                };
                for obj in hit.pin.into_iter().chain(hit.objects.iter().copied()) {
                    let o = &doc.objects[obj];
                    let name = reference(o);
                    add(
                        name.clone(),
                        o.kind,
                        Rank::Direct,
                        match hit.kind {
                            "box" => "symbol box",
                            "wire" => "wire segment",
                            _ => "pin",
                        }
                        .into(),
                    );
                    for u in &o.usages {
                        if u.usage.is_none() {
                            continue;
                        }
                        for role in &u.roles {
                            add(
                                u.id.clone(),
                                u.kind,
                                Rank::Role,
                                format!("{} via {} role {}", hit.kind, name, role.role),
                            );
                        }
                    }
                }
            }
        });
    }
    let explicit = c.anchor.as_ref().map(|anchor| {
        let name = c.target.as_ref().unwrap_or(anchor);
        let matched = c.target.as_ref().and_then(|r| found.remove(r));
        let kind = match name.chars().next() {
            Some('#') if name.contains(':') => "terminal",
            Some('#') => "instance",
            Some('&') => "net",
            _ => matched.as_ref().map_or("object", |m| m.kind),
        };
        let evidence = match (&c.target, c.origin) {
            (None, _) => "unresolved anchor",
            (_, None) => "unplaced anchor",
            _ => "anchor",
        };
        json!({"ref": name, "kind": kind, "distance": matched.map(|m|m.distance), "evidence": evidence})
    });
    let mut candidates: Vec<_> = found.into_iter().collect();
    candidates.sort_by(|(a, x), (b, y)| {
        (x.relation, x.rank)
            .cmp(&(y.relation, y.rank))
            .then_with(|| x.distance.total_cmp(&y.distance))
            .then_with(|| a.cmp(b))
    });
    let n = LIMIT - usize::from(explicit.is_some());
    let truncated = partial || candidates.len() > n;
    let mut groups: [Vec<Value>; 3] = Default::default();
    for (name, m) in candidates.into_iter().take(n) {
        groups[m.relation].push(json!({"ref":name,"kind":m.kind,"distance":m.distance,"evidence":m.evidence}));
    }
    let mut row = json!({
        "thread":thread,"file":c.file,"file_index":c.file_index,"line":c.line,"id":key(c,k),"scope":c.scope,
        "status":if c.resolved {"resolved"} else {"open"},"by":c.by,"time":c.time,"modified":c.modified,
        "layer":c.layer.as_deref().unwrap_or("default"),"text":c.text,"reply":c.reply,
        "anchor":c.anchor,"target":c.target,"origin":c.origin,"bounds":c.bounds,"mark_count":c.marks.len(),
        "point_count":c.marks.iter().map(|m|m.points.len()).sum::<usize>(),"length":length,
        "explicit_anchor":explicit,"intersects":groups[0],"encloses":groups[1],"nearby":groups[2],"truncated":truncated
    });
    if c.incomplete {
        row["incomplete"] = Value::Bool(true);
    }
    row
}

/// The compact, level-grouped inspection, without the marks' point arrays.
pub fn summary(doc: &Document, selection: &[Selection<'_>]) -> Vec<Value> {
    selection
        .iter()
        .map(|s| {
            let index = Index::new(s.level);
            let threads = super::drawing::thread_numbers(s.level);
            let comments: Vec<_> =
                s.indices.iter().map(|&k| about(doc, &index, &s.level.comments[k], k, threads[k])).collect();
            json!({"level":s.level.title,"host":s.level.host,"comments":comments})
        })
        .collect()
}
