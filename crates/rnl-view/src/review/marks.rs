//! SVG pixels, with y down. Use the same mark dimensions as the scene-space bounds.
use super::geometry::*;
use crate::overlays::esc;
use crate::CommentMark;
use std::fmt::Write;

pub(super) fn is_point(m: &CommentMark) -> bool {
    m.kind == "CIRCLE" && m.points.len() == 1 && m.params.len() == 1 && number(m, "radius") == Some(0.5)
}

fn param<'a>(m: &'a CommentMark, name: &str) -> Option<&'a str> {
    m.params.get(name)?.as_str()
}

fn text(out: &mut String, m: &CommentMark, [x, y]: Point, size: f64, ink: &str) -> Bounds {
    let value = m.text.as_deref().unwrap_or_default();
    let width = size * value.chars().map(|c| rnl_render::Face::REGULAR.advance(c).unwrap_or(1.)).sum::<f64>();
    let (anchor, left) = match param(m, "halign") {
        Some("middle") => ("middle", -width / 2.),
        Some("end") => ("end", -width),
        _ => ("start", 0.),
    };
    let (baseline, top) = match param(m, "valign") {
        Some("middle") => ("central", -0.5),
        Some("top") => ("hanging", 0.),
        Some("bottom") => ("text-after-edge", -1.),
        _ => ("auto", -0.8),
    };
    let turn = -number(m, "rotate").unwrap_or(0.);
    let _ = write!(
        out,
        r#"<text x="{x}" y="{y}" font-size="{size}" text-anchor="{anchor}" dominant-baseline="{baseline}" transform="rotate({turn} {x} {y})" fill="{ink}" stroke="none">{}</text>"#,
        esc(value)
    );
    let (s, c) = (libm::sin(turn.to_radians()), libm::cos(turn.to_radians()));
    let top = top * size;
    let box_ = grow([left, top, left + width, top + size], size * 0.2);
    extent(corners(box_).map(|[a, b]| [x + a * c - b * s, y + a * s + b * c])).unwrap()
}

fn arrow(out: &mut String, tip: Point, from: Point, size: f64, ink: &str, include: &mut impl FnMut(Bounds)) {
    let d = distance(tip, from);
    if d == 0. {
        return;
    }
    let [x, y] = tip;
    let (u, v) = ((x - from[0]) * size / d, (y - from[1]) * size / d);
    let [a, b] = [x - u - v * 0.35, y - v + u * 0.35];
    let [c, e] = [x - u + v * 0.35, y - v - u * 0.35];
    include(extent([tip, [a, b], [c, e]]).unwrap());
    let _ = write!(out, r#"<path class="head" fill="{ink}" stroke="none" d="M{x} {y} L{a} {b} L{c} {e} Z"/>"#);
}

/// Write the arc command and return points along the tangents for the two arrowheads.
fn arc(out: &mut String, a: Point, b: Point, c: Point) -> (Point, Point) {
    let Some(((x, y), r)) = arc_circle(a, b, c) else {
        let _ = write!(out, " L{} {}", c[0], c[1]);
        return (c, a);
    };
    let angle = |p: Point| libm::atan2(p[1] - y, p[0] - x);
    let span = |p| (angle(p) - angle(a)).rem_euclid(std::f64::consts::TAU);
    let sweep = span(b) < span(c);
    let large = (span(c) > std::f64::consts::PI && sweep) || (span(c) < std::f64::consts::PI && !sweep);
    let _ = write!(out, " A{r} {r} 0 {} {} {} {}", u8::from(large), u8::from(sweep), c[0], c[1]);
    let tangent = |[px, py]: Point, sign: f64| [px - sign * (py - y), py + sign * (px - x)];
    let s = if sweep { 1. } else { -1. };
    (tangent(a, s), tangent(c, -s))
}

#[inline(never)]
pub(super) fn paint(
    out: &mut String,
    m: &CommentMark,
    origin: Point,
    scale: f64,
    ink: &str,
    dark: bool,
    include: &mut impl FnMut(Bounds),
) {
    let at = |p| {
        let [x, y] = absolute(p, origin);
        [x * scale, -y * scale]
    };
    let Some(&first) = m.points.first() else { return };
    let [x, y] = at(first);
    if is_point(m) {
        include(grow([x, y, x, y], 9.));
        let _ = write!(
            out,
            r#"<g class="comment-point" transform="translate({x} {y})"><path d="M-8 0H8M0 -8V8" fill="none" stroke="{ink}" stroke-width="1.6" stroke-linecap="round"/><circle r="3.5" fill="{ink}" stroke="none"/></g>"#
        );
        return;
    }
    if m.kind == "TEXT" {
        let size = number(m, "size").unwrap_or(1.) * scale;
        for &p in &m.points {
            include(text(out, m, at(p), size, ink));
        }
        return;
    }
    let filled = m.params.get("fill").is_some_and(|v| v != "none");
    let style = |out: &mut String, width: f64| {
        let _ = write!(out, r#" stroke="{ink}" stroke-width="{width}""#);
        if filled {
            let alpha = if dark { "0.18" } else { "0.12" };
            let _ = write!(out, r#" fill="{ink}" fill-opacity="{alpha}""#);
        } else {
            out.push_str(" fill=\"none\"");
        }
    };
    if matches!(m.kind, "CIRCLE" | "RECTANGLE" | "ELLIPSE") {
        ellipses(m, |center, [w, h]| {
            let [x, y] = at(center);
            let (rx, ry) = (w * scale, h * scale);
            match m.kind {
                "CIRCLE" => write!(out, r#"<circle cx="{x}" cy="{y}" r="{rx}""#),
                "ELLIPSE" => write!(out, r#"<ellipse cx="{x}" cy="{y}" rx="{rx}" ry="{ry}""#),
                _ => write!(out, r#"<rect x="{}" y="{}" width="{}" height="{}""#, x - rx, y - ry, 2. * rx, 2. * ry),
            }
            .unwrap();
            style(out, 1.6);
            out.push_str("/>");
        });
        return;
    }
    let points = match m.kind {
        "ARC" if m.points.len() < 3 => return,
        "ARC" => &m.points[..3],
        "BEZIER" if m.points.len() < 4 => return,
        _ => &m.points[..],
    };
    let p: Vec<_> = points.iter().copied().map(at).collect();
    if p.len() < 2 {
        return;
    }
    let end = *p.last().unwrap();
    let cap = param(m, "cap");
    let width = if cap == Some("round") && m.kind != "ARC" { 2.2 } else { 1.6 };
    if m.kind == "LINE" && p.len() == 2 && p[0] == end {
        let _ = write!(out, r#"<circle cx="{x}" cy="{y}" r="{}" fill="{ink}" stroke="none"/>"#, width / 2.);
        return;
    }
    let _ = write!(out, r#"<path d="M{x} {y}"#);
    let (start_from, end_from) = match m.kind {
        "ARC" => arc(out, p[0], p[1], end),
        "BEZIER" => {
            for triple in p[1..].as_chunks::<3>().0 {
                out.push_str(" C");
                for [u, v] in triple {
                    let _ = write!(out, " {u} {v}");
                }
            }
            (*p.iter().find(|&&q| q != p[0]).unwrap_or(&p[0]), *p.iter().rev().find(|&&q| q != end).unwrap_or(&end))
        }
        _ => {
            for [u, v] in &p[1..] {
                let _ = write!(out, " L{u} {v}");
            }
            (p[1], p[p.len() - 2])
        }
    };
    out.push('"');
    style(out, width);
    if let Some(v @ ("butt" | "round" | "square")) = cap {
        let _ = write!(out, r#" stroke-linecap="{v}""#);
    }
    if let Some(v @ ("miter" | "round" | "bevel")) = param(m, "join") {
        let _ = write!(out, r#" stroke-linejoin="{v}""#);
    }
    out.push_str("/>");
    let size = number(m, "arrowsize").filter(|&v| v > 0.).unwrap_or(0.6) * scale;
    let ends = param(m, "arrow");
    if matches!(ends, Some("start" | "both")) {
        arrow(out, p[0], start_from, size, ink, include);
    }
    if matches!(ends, Some("end" | "both")) {
        arrow(out, end, end_from, size, ink, include);
    }
}
