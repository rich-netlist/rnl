//! A shared scene-space description for bounds, inspection and overlay drawing.
use crate::CommentMark;
use std::f64::consts::TAU;

pub(super) type Point = [f64; 2];
pub(super) type Bounds = [f64; 4];

pub(super) fn distance(a: Point, b: Point) -> f64 {
    libm::hypot(a[0] - b[0], a[1] - b[1])
}

pub(super) fn union(a: Bounds, b: Bounds) -> Bounds {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

pub(super) fn grow([x, y, r, t]: Bounds, d: f64) -> Bounds {
    [x - d, y - d, r + d, t + d]
}

pub(super) fn extent(points: impl IntoIterator<Item = Point>) -> Option<Bounds> {
    points.into_iter().map(|[x, y]| [x, y, x, y]).reduce(union)
}

pub(super) fn corners([x, y, r, t]: Bounds) -> [Point; 5] {
    [[x, y], [r, y], [r, t], [x, t], [x, y]]
}

pub(super) fn number(m: &CommentMark, name: &str) -> Option<f64> {
    m.params.get(name)?.as_f64()
}

pub(super) fn absolute([x, y]: Point, [a, b]: Point) -> Point {
    [x + a, y + b]
}

fn cubic(p: &[Point], t: f64) -> Point {
    let s = 1. - t;
    [0, 1].map(|i| s * s * s * p[0][i] + 3. * s * s * t * p[1][i] + 3. * s * t * t * p[2][i] + t * t * t * p[3][i])
}

// Include extrema, not the off-curve control handles, even when building only a Document.
fn bezier_extrema(p: &[Point], mut add: impl FnMut(Point)) {
    add(p[0]);
    add(p[3]);
    for i in 0..2 {
        let a = p[3][i] - 3. * p[2][i] + 3. * p[1][i] - p[0][i];
        let b = 2. * (p[2][i] - 2. * p[1][i] + p[0][i]);
        let c = p[1][i] - p[0][i];
        let d = b * b - 4. * a * c;
        if d < 0. {
            continue;
        }
        let roots = if a == 0. { [-c / b, 0.] } else { [(-b - d.sqrt()) / (2. * a), (-b + d.sqrt()) / (2. * a)] };
        for t in roots {
            if t > 0. && t < 1. {
                add(cubic(p, t));
            }
        }
    }
}

pub(super) fn ellipses(m: &CommentMark, mut visit: impl FnMut(Point, Point)) {
    let p = &m.points;
    if m.kind == "CIRCLE" {
        if let Some(r) = number(m, "radius") {
            for &center in p {
                visit(center, [r.abs(); 2]);
            }
        } else if p.len() >= 2 {
            visit(p[0], [distance(p[0], p[1]); 2]);
        }
    } else if let (Some(w), Some(h)) = (number(m, "width"), number(m, "height")) {
        for &center in p {
            visit(center, [w.abs() / 2., h.abs() / 2.]);
        }
    } else if p.len() >= 2 {
        let [x, y, r, t] = extent(p[..2].iter().copied()).unwrap();
        visit([(x + r) / 2., (y + t) / 2.], [(r - x) / 2., (t - y) / 2.]);
    }
}

// Treat nearly collinear decimal coordinates as a straight segment, as on the canvas.
pub(super) fn arc_circle(a: Point, b: Point, c: Point) -> Option<((f64, f64), f64)> {
    let det = 2. * (a[0] * (b[1] - c[1]) + b[0] * (c[1] - a[1]) + c[0] * (a[1] - b[1]));
    if det.abs() < 1e-9 {
        return None;
    }
    rnl_render::circle3(a.into(), b.into(), c.into())
}

fn arc(p: &[Point], samples: usize, mut add: impl FnMut(Point)) {
    let [a, b, c, ..] = p else { return };
    add(*a);
    if let Some(((x, y), r)) = arc_circle(*a, *b, *c) {
        let angle = |p: Point| libm::atan2(p[1] - y, p[0] - x);
        let start = angle(*a);
        let mut sweep = (angle(*c) - start).rem_euclid(TAU);
        if (angle(*b) - start).rem_euclid(TAU) > sweep {
            sweep -= TAU;
        }
        if samples == 0 {
            for (k, pt) in [[x + r, y], [x, y + r], [x - r, y], [x, y - r]].into_iter().enumerate() {
                let delta = (k as f64 * TAU / 4. - start) * sweep.signum();
                if delta.rem_euclid(TAU) <= sweep.abs() {
                    add(pt);
                }
            }
        } else {
            for k in 1..samples {
                let t = start + sweep * k as f64 / samples as f64;
                add([x + r * libm::cos(t), y + r * libm::sin(t)]);
            }
        }
    }
    add(*c);
}

pub(crate) fn bounds(marks: &[CommentMark], origin: Point) -> Option<Bounds> {
    let mut result = None;
    let mut add = |p| {
        let [x, y] = absolute(p, origin);
        let b = [x, y, x, y];
        result = Some(result.map_or(b, |old| union(old, b)));
    };
    for m in marks {
        match m.kind {
            "CIRCLE" | "ELLIPSE" | "RECTANGLE" => ellipses(m, |[x, y], [w, h]| {
                add([x - w, y - h]);
                add([x + w, y + h]);
            }),
            "BEZIER" => {
                for curve in m.points.windows(4).step_by(3) {
                    bezier_extrema(curve, &mut add);
                }
            }
            "ARC" => arc(&m.points, 0, &mut add),
            _ => m.points.iter().copied().for_each(&mut add),
        }
    }
    result
}

/// The centre lines of marks. Only explicit inspection samples curves.
pub(super) fn paths(m: &CommentMark, origin: Point, mut visit: impl FnMut(&[Point])) {
    let at = |p| absolute(p, origin);
    match m.kind {
        "CIRCLE" | "ELLIPSE" | "RECTANGLE" => ellipses(m, |center, [w, h]| {
            let [x, y] = at(center);
            if m.kind == "RECTANGLE" {
                visit(&corners([x - w, y - h, x + w, y + h]));
            } else {
                let mut p: Vec<_> = (0..48)
                    .map(|i| {
                        let a = i as f64 * TAU / 48.;
                        [x + w * libm::cos(a), y + h * libm::sin(a)]
                    })
                    .collect();
                p.push(p[0]);
                visit(&p);
            }
        }),
        "BEZIER" if m.points.len() >= 4 => {
            let mut p = vec![at(m.points[0])];
            for curve in m.points.windows(4).step_by(3) {
                p.extend((1..=16).map(|i| at(cubic(curve, i as f64 / 16.))));
            }
            visit(&p);
        }
        "ARC" => {
            let mut p = Vec::new();
            arc(&m.points, 48, |q| p.push(at(q)));
            if !p.is_empty() {
                visit(&p);
            }
        }
        "LINE" | "TEXT" if !m.points.is_empty() => visit(&m.points.iter().copied().map(at).collect::<Vec<_>>()),
        _ => {}
    }
}
