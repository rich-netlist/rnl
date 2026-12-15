//! Offline overlays live in a separate SVG group. They never enter the hit list or solver.
use super::geometry::*;
use super::spatial::{reference, scene};
use super::{key, Selection};
use crate::overlays::{attribute, badge, esc, rect};
use crate::{Comment, Document, Level};
use std::collections::HashMap;
use std::fmt::Write;

fn color(layer: Option<&str>, dark: bool) -> &'static str {
    let pair = match layer {
        Some("red") => ["#d6334c", "#ff6b7f"],
        Some("orange") => ["#d96b00", "#ffa94d"],
        Some("blue") => ["#0b7285", "#3bc9db"],
        Some("green") => ["#2b8a3e", "#69db7c"],
        _ => ["#7048e8", "#9775fa"],
    };
    pair[usize::from(dark)]
}

fn anchor(doc: &Document, level: &Level, c: &Comment) -> Option<Bounds> {
    let target = c.target.as_ref()?;
    let mut result = None;
    let mut nearest = f64::INFINITY;
    let focus = c.bounds.map(|[x, y, r, t]| [(x + r) / 2., (y + t) / 2.]);
    for h in &level.hits {
        if !matches!(h.kind, "box" | "wire" | "pin")
            || !h.objects.iter().chain(h.pin.iter()).any(|&k| reference(&doc.objects[k]) == *target)
        {
            continue;
        }
        let Some(b) = extent(h.points.iter().map(|&p| scene(p, level.scale))) else { continue };
        if target.starts_with('&') {
            // For a long net show its nearest visible part, not an unrelated origin at (0,0).
            for (k, &p) in h.points.iter().enumerate() {
                let a = scene(p, level.scale);
                let q = if let (Some(f), Some(&end)) = (focus, h.points.get(k + 1)) {
                    super::spatial::closest(f, a, scene(end, level.scale))
                } else {
                    a
                };
                let d = focus.map_or(0., |f| distance(f, q));
                if d < nearest {
                    nearest = d;
                    result = extent([q]);
                }
            }
        } else {
            result = Some(result.map_or(b, |old| union(old, b)));
        }
    }
    if result.is_none() && !target.starts_with('&') {
        result = extent(c.origin);
    }
    result
}

fn paint(out: &mut String, c: &Comment, scale: f64, ink: &str) {
    let Some(origin) = c.origin else { return };
    let px = |[x, y]: Point| [x * scale, -y * scale];
    for m in &c.marks {
        if m.kind == "TEXT" {
            let [x, y] = px(absolute(m.points[0], origin));
            let size = number(m, "size").unwrap_or(1.) * scale;
            let turn = -number(m, "rotate").unwrap_or(0.);
            let align = match m.params.get("halign").and_then(|v| v.as_str()) {
                Some("middle") => "middle",
                Some("end") => "end",
                _ => "start",
            };
            let text = esc(m.text.as_deref().unwrap_or_default());
            let _ = write!(
                out,
                r#"<text x="{x}" y="{y}" text-anchor="{align}" font-size="{size}" transform="rotate({turn} {x} {y})" fill="{ink}" stroke="none">{text}</text>"#
            );
            continue;
        }
        paths(m, origin, |p| {
            if p.len() < 2 {
                return;
            }
            let [x, y] = px(p[0]);
            let _ = write!(out, r#"<path d="M{x} {y}"#);
            if m.kind == "BEZIER" {
                for triple in m.points[1..].as_chunks::<3>().0 {
                    out.push('C');
                    for &q in triple {
                        let [x, y] = px(absolute(q, origin));
                        let _ = write!(out, " {x} {y}");
                    }
                }
            } else {
                for &q in &p[1..] {
                    let [x, y] = px(q);
                    let _ = write!(out, " L{x:.4} {y:.4}");
                }
            }
            out.push_str("\"/>");
            let arrow = m.params.get("arrow").and_then(|v| v.as_str());
            let size = number(m, "arrowsize").filter(|v| *v > 0.).unwrap_or(0.6) * scale;
            let last = p.len() - 1;
            for (name, k, j) in [("start", 0, 1), ("end", last, last - 1)] {
                if arrow != Some("both") && arrow != Some(name) {
                    continue;
                }
                let tip = px(p[k]);
                let base = px(p[j]);
                let d = distance(tip, base);
                if d == 0. {
                    continue;
                }
                let [x, y] = tip;
                let (u, v) = ((x - base[0]) * size / d, (y - base[1]) * size / d);
                let _ = write!(
                    out,
                    r#"<path fill="{ink}" d="M{x} {y} L{} {} L{} {} Z"/>"#,
                    x - u - v * 0.35,
                    y - v + u * 0.35,
                    x - u + v * 0.35,
                    y - v - u * 0.35
                );
            }
        });
    }
}

pub(super) fn thread_numbers(level: &Level) -> Vec<usize> {
    let ids: HashMap<_, _> =
        level.comments.iter().enumerate().filter_map(|(k, c)| Some(((&c.file, c.id.as_ref()?), k))).collect();
    let mut numbers = vec![0; level.comments.len()];
    for start in 0..numbers.len() {
        if numbers[start] != 0 {
            continue;
        }
        let mut k = start;
        let mut chain = Vec::new();
        while numbers[k] == 0 {
            numbers[k] = start + 1;
            chain.push(k);
            let c = &level.comments[k];
            let Some(&parent) = c.reply.as_ref().and_then(|id| ids.get(&(&c.file, id))) else {
                numbers[k] = k + 1;
                break;
            };
            k = parent;
        }
        for i in chain {
            numbers[i] = numbers[k];
        }
    }
    numbers
}

/// Overlay the selected comments on the level's SVG. Crop only the export window.
pub fn svg(doc: &Document, s: &Selection<'_>, mut base: String, crop: bool, dark: bool) -> Result<String, String> {
    let level = s.level;
    let scale = level.scale;
    let paper = if dark { "#17191d" } else { "#ffffff" };
    let ids = thread_numbers(level);
    let mut overlay = String::new();
    let mut region = None;
    let mut include = |b| region = Some(region.map_or(b, |old| union(old, b)));
    for &k in &s.indices {
        let c = &level.comments[k];
        let color = color(c.layer.as_deref(), dark);
        let anchor = if crop || c.bounds.is_none() { anchor(doc, level, c) } else { None };
        let Some(b) = c.bounds.or(anchor) else { continue };
        let pixels = |[x, y, r, t]: Bounds| [x * scale, -t * scale, r * scale, -y * scale];
        if let Some(a) = anchor {
            include(pixels(a));
        }
        let b = pixels(b);
        include(b);
        let _ = write!(
            overlay,
            r#"<g class="comment" data-comment="{}" data-layer="{}" stroke="{color}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" fill="none">"#,
            esc(&key(c, k)),
            esc(c.layer.as_deref().unwrap_or("default"))
        );
        paint(&mut overlay, c, scale, color);
        overlay.push_str("</g>");
        let (tag, box_) = badge(&ids[k].to_string(), [b[0], b[1] - 12.], color, "comment-number", true, paper);
        overlay.push_str(&tag);
        include(box_);
    }
    let Some(mut b) = region else {
        return if crop {
            Err("the selected comment has no drawable marks or located anchor to crop".into())
        } else {
            Ok(base)
        };
    };
    if !crop {
        if let Some((_, tail)) = base.split_once("viewBox=\"") {
            let v: Vec<f64> =
                tail.split('"').next().unwrap_or_default().split_whitespace().filter_map(|n| n.parse().ok()).collect();
            if let [x, y, w, h] = v[..] {
                b = union(b, [x, y, x + w, y + h]);
            }
        }
    }
    b = grow(b, if crop { 8. * scale } else { 4. });
    if !b.iter().all(|x| x.is_finite()) {
        return Err("comment bounds exceed the drawing range".into());
    }
    let [x, y, r, t] = b;
    let (w, h) = (r - x, t - y);
    if !w.is_finite() || !h.is_finite() || w <= 0. || h <= 0. {
        return Err("invalid comment window".into());
    }
    attribute(&mut base, "viewBox", &format!("{x} {y} {w} {h}"))?;
    attribute(&mut base, "width", &format!("{:.0}", w.ceil()))?;
    attribute(&mut base, "height", &format!("{:.0}", h.ceil()))?;
    let backdrop = format!(r#"<rect class="backdrop" {} fill="{paper}"/>"#, rect(b));
    if let Some(start) = base.find("<rect class=\"backdrop\"") {
        let end = start + base[start..].find("/>").ok_or("invalid backdrop")? + 2;
        base.replace_range(start..end, &backdrop);
    } else {
        let start = base.find('>').ok_or("invalid SVG")? + 1;
        base.insert_str(start, &backdrop);
    }
    if dark {
        for (light, dark) in [("#000000", "#e9ecef"), ("#1d1d1f", "#e9ecef"), ("#6b6b70", "#ced4da")] {
            for field in ["stroke", "fill"] {
                base = base.replace(&format!("{field}=\"{light}\""), &format!("{field}=\"{dark}\""));
            }
        }
    }
    let end = base.rfind("</svg>").ok_or("invalid SVG")?;
    base.insert_str(end, &overlay);
    Ok(base)
}

#[cfg(test)]
#[test]
fn context_leaves_eight_scene_units_beyond_the_stroke() {
    use rnl_runtime::source::MemoryProvider;

    let files = MemoryProvider::new()
        .with("ink.sp", "* ink\nR1 a 0 1k\n* @RNL(type=\"comment\", id=\"ink\") { @LINE {(0,0) (100,-10)} }\n.end\n");
    let doc = crate::build("ink.sp", &files, &crate::BuildOptions::default()).unwrap();
    let selected = super::select(&doc, &super::Filter::default()).unwrap();
    let s = &selected[0];
    let base = r#"<svg width="1" height="1" viewBox="0 0 1 1"></svg>"#;
    let drawing = svg(&doc, s, base.into(), true, false).unwrap();
    let view = drawing.split_once("viewBox=\"").unwrap().1.split('"').next().unwrap();
    let b: Vec<f64> = view.split_whitespace().map(|n| n.parse().unwrap()).collect();
    let bounds = s.level.comments[0].bounds.unwrap();
    assert!(((b[0] + b[2]) / s.level.scale - bounds[2] - 8.).abs() < 1e-8);
}
