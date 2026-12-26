//! Offline overlays live in a separate SVG group. They never enter the hit list or solver.
use super::geometry::*;
use super::marks::{is_point, paint};
use super::spatial::{closest, reference};
use super::{bucket, key, Selection, Threads};
use crate::overlays::{attribute, esc, rect};
use crate::{Comment, Document, Level};
use std::collections::HashMap;
use std::fmt::Write;

#[derive(Default)]
pub struct ReviewDrawOptions {
    pub crop: bool,
    pub dark: bool,
    pub paper: Option<String>,
    /// Map the native drawing inks for dark paper. A viewer may instead theme the base itself.
    pub recolor_base: bool,
}

fn color(layer: &str, dark: bool) -> &'static str {
    let pair = match layer {
        "red" => ["#d6334c", "#ff6b7f"],
        "orange" => ["#d96b00", "#ffa94d"],
        "blue" => ["#0b7285", "#3bc9db"],
        "green" => ["#2b8a3e", "#69db7c"],
        _ => ["#7048e8", "#9775fa"],
    };
    pair[usize::from(dark)]
}

fn pixels([x, y]: Point, scale: f64) -> Point {
    [x * scale, -y * scale]
}

fn center([x, y, r, t]: Bounds) -> Point {
    [(x + r) / 2., (y + t) / 2.]
}

fn at([x, y]: Point) -> Bounds {
    [x, y, x, y]
}

/// Hits and usage frames are already in SVG pixels. A net's attached symbols do not locate its wires.
fn anchor(doc: &Document, level: &Level, c: &Comment) -> Option<Bounds> {
    let target = c.target.as_deref().or_else(|| {
        let name = c.anchor.as_deref()?;
        level.usages.iter().any(|u| u.kind == "group" && u.id == name && u.frame.is_some()).then_some(name)
    })?;
    if target.starts_with('#') && target.contains(':') {
        if let Some(p) = c.origin {
            return Some(at(pixels(p, level.scale)));
        }
    }
    anchor_geometry(doc, level, target)
        .or_else(|| c.origin.filter(|_| !target.starts_with('&')).map(|p| at(pixels(p, level.scale))))
}

fn anchor_geometry(doc: &Document, level: &Level, target: &str) -> Option<Bounds> {
    let bare = target.strip_prefix(['#', '&']).unwrap_or(target);
    let k = doc.objects.iter().position(|o| {
        o.level == level.host
            && match target.as_bytes().first() {
                Some(b'#') => matches!(o.kind, "instance" | "bundle" | "pin"),
                Some(b'&') => o.kind == "net",
                _ => matches!(o.kind, "usage" | "group"),
            }
            && (o.name == bare || o.name == target || reference(o) == target)
    })?;
    let hits = || level.hits.iter().filter(|h| h.objects.contains(&k));
    let box_of = |kind: &str| hits().find(|h| h.kind == kind).and_then(|h| extent(h.points.iter().copied()));
    if doc.objects[k].kind != "net" {
        if let Some(b) = box_of("box") {
            return Some(b);
        }
    }
    if let Some(f) = level.usages.iter().find(|u| u.object == k).and_then(|u| u.frame.as_ref()) {
        return Some(f.bounds);
    }
    let wires = || hits().filter(|h| h.kind == "wire");
    if let Some(b) = extent(wires().flat_map(|h| h.points.iter().copied())) {
        let focus = center(b);
        let nearest = wires()
            .flat_map(|h| h.points.windows(2))
            .map(|w| closest(focus, w[0], w[1]))
            .min_by(|a, b| distance(focus, *a).total_cmp(&distance(focus, *b)));
        return Some(at(nearest.unwrap_or(focus)));
    }
    extent(hits().filter(|h| h.kind == "pin").filter_map(|h| h.points.first().copied()))
        .map(|b| at(center(b)))
        .or_else(|| box_of("label"))
}

const BUBBLE: &str = "M-8 -9h16a3 3 0 0 1 3 3v9a3 3 0 0 1-3 3h-8l-4 3v-3h-4a3 3 0 0 1-3-3v-9a3 3 0 0 1 3-3z";

#[derive(Default)]
struct Place {
    anchor: Option<Bounds>,
    first: Option<Point>,
    point: Option<Point>,
    corner: Option<Point>,
}

impl Place {
    fn mark(&mut self, c: &Comment, scale: f64) {
        let Some(origin) = c.origin else { return };
        let Some(mark) = c.marks.iter().find(|m| !m.points.is_empty()) else { return };
        let p = pixels(absolute(mark.points[0], origin), scale);
        self.first = Some(p);
        self.point = is_point(mark).then_some(p);
        if self.anchor.is_none()
            && c.marks.iter().any(|m| m.kind == "BEZIER" || m.kind == "LINE" && !m.params.contains_key("arrow"))
        {
            self.corner = c.bounds.map(|b| pixels([b[2], b[3]], scale));
        }
    }
}

#[derive(Default)]
struct Row {
    count: usize,
    point: Option<Point>,
}

struct Badge {
    thread: String,
    layer: &'static str,
    count: usize,
    resolved: bool,
    center: Point,
    point: Option<Point>,
    corner: bool,
    frame: bool,
    index: usize,
}

fn row_key(p: Point) -> [u64; 2] {
    p.map(|v| if v == 0. { 0 } else { v.to_bits() })
}

fn badge(out: &mut String, badge: Badge, row: &Row, dark: bool, paper: &str) -> Bounds {
    let Badge { thread, layer, count, resolved, center: [x, y], point, corner, index, .. } = badge;
    let shift = (index as f64 - (row.count - 1) as f64 / 2.) * 26.;
    let mut x = x + shift;
    let mut y = y;
    if corner {
        x += 10.;
        y -= 10.;
    } else if let Some([px, py]) = point.or(row.point) {
        if (px - x).abs() < 20. && (py - y).abs() < 18. {
            y += if py < y { 20. } else { -20. };
        }
    }
    let ink = color(layer, dark);
    let label = if dark { "#111317" } else { "#ffffff" };
    let class = if resolved { "comment-badge resolved" } else { "comment-badge" };
    let opacity = if resolved { r#" opacity="0.45""# } else { "" };
    let _ = write!(
        out,
        r#"<g class="{class}" data-thread="{thread}" data-layer="{layer}"{opacity} transform="translate({x} {y})"><path d="{BUBBLE}" fill="{ink}" stroke="{paper}" stroke-width="1.2" stroke-linejoin="round"/><text x="0" y="-1.5" text-anchor="middle" dominant-baseline="central" font-size="10" font-weight="700" fill="{label}" stroke="none">{count}</text></g>"#
    );
    [x - 12., y - 10., x + 12., y + 10.]
}

#[inline(never)]
fn draw(doc: &Document, s: &Selection<'_>, dark: bool, paper: &str, crop: bool) -> (String, Option<Bounds>) {
    let level = s.level;
    let scale = level.scale;
    let threads = Threads::new(level);
    let mut groups = vec![Vec::new(); level.comments.len()];
    for &i in &s.indices {
        groups[threads.root[i]].push(i);
    }
    let mut region = None;
    let mut include = |b| region = Some(region.map_or(b, |old| union(old, b)));
    let mut out = String::from(r#"<g class="comment-marks" pointer-events="none">"#);
    let mut badges = Vec::new();
    let mut rows = HashMap::new();
    // A hidden first record still determines the thread's position in a row.
    for &root in &threads.root {
        let mut group = std::mem::take(&mut groups[root]);
        if group.is_empty() {
            continue;
        }
        group.sort_by_key(|&i| i != root);
        let first = &level.comments[root];
        let thread = esc(&key(first, root));
        let resolved = threads.resolved[root];
        let mut place = Place { anchor: anchor(doc, level, first), ..Default::default() };
        // A reply can refer to a different object. Keep its crop independent of the root badge.
        let mut frame = !crop || group[0] == root || place.anchor.is_none();
        let mut located = false;
        for &i in &group {
            let c = &level.comments[i];
            if let Some(b) = if i == root { place.anchor } else { anchor(doc, level, c) } {
                include(b);
                located = true;
            }
            let Some(origin) = c.origin else { continue };
            if c.marks.is_empty() {
                continue;
            }
            if place.first.is_none() {
                place.mark(c, scale);
            }
            if let Some([x, y, r, t]) = c.bounds {
                include([x * scale, -t * scale, r * scale, -y * scale]);
                located = true;
            }
            let layer = bucket(c.layer.as_deref().unwrap_or_default());
            let class = if resolved { "comment resolved" } else { "comment" };
            let opacity = if resolved { r#" opacity="0.35""# } else { "" };
            let _ = write!(
                out,
                r#"<g class="{class}" data-comment="{}" data-thread="{thread}" data-layer="{layer}"{opacity}>"#,
                esc(&key(c, i))
            );
            for mark in &c.marks {
                paint(&mut out, mark, origin, scale, color(layer, dark), dark, &mut include);
            }
            out.push_str("</g>");
        }
        if !located {
            if let Some(b) = place.anchor {
                include(b);
            }
            frame = true;
        }
        if first.id.is_none() {
            continue;
        }
        let Some([x, y]) = place.anchor.map(center).or(place.corner).or(place.first) else { continue };
        let layer = bucket(level.comments[group[0]].layer.as_deref().unwrap_or_default());
        // Group identical coordinates (including signed zero), keeping thread order for painting.
        let row = rows.entry(row_key([x, y])).or_insert_with(Row::default);
        row.point = row.point.or(place.point);
        badges.push(Badge {
            thread,
            layer,
            count: group.len(),
            resolved,
            center: [x, y],
            point: place.point,
            corner: place.corner.is_some(),
            frame,
            index: row.count,
        });
        row.count += 1;
    }
    for item in badges {
        let row = &rows[&row_key(item.center)];
        let frame = item.frame;
        let bounds = badge(&mut out, item, row, dark, paper);
        if frame {
            include(bounds);
        }
    }
    out.push_str("</g>");
    (out, region)
}

/// Overlay the selected comments on the level's SVG. Crop only the export window.
pub fn svg(doc: &Document, s: &Selection<'_>, base: String, crop: bool, dark: bool) -> Result<String, String> {
    svg_with(doc, s, base, &ReviewDrawOptions { crop, dark, paper: None, recolor_base: dark })
}

fn valid_paper(s: &str) -> bool {
    matches!(s.len(), 4 | 7 | 9) && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

impl ReviewDrawOptions {
    /// Validate a request even when a document has no matching levels to paint.
    pub fn validate(&self) -> Result<(), String> {
        if self.paper.as_deref().is_some_and(|v| !valid_paper(v)) {
            return Err("comment paper must be #RGB, #RRGGBB or #RRGGBBAA".into());
        }
        Ok(())
    }
}

// The renderer puts its drawing between the flat usage fills and the usage/current overlays.
fn recolor(base: &mut String, after_paper: usize) {
    let start = base
        .find("<g class=\"usage-underlays\"")
        .and_then(|i| base[i..].find("</g>").map(|j| i + j + 4))
        .unwrap_or(after_paper);
    let end = ["usage-overlays", "current-overlays", "comment-marks"]
        .into_iter()
        .filter_map(|name| base[start..].find(&format!("<g class=\"{name}\"")))
        .min()
        .map_or(base.len(), |n| start + n);
    let mut drawing = base[start..end].to_string();
    for (light, dark) in [("#000000", "#e9ecef"), ("#1d1d1f", "#e9ecef"), ("#6b6b70", "#ced4da")] {
        for field in ["stroke", "fill"] {
            drawing = drawing.replace(&format!("{field}=\"{light}\""), &format!("{field}=\"{dark}\""));
        }
    }
    base.replace_range(start..end, &drawing);
}

/// Paint on a native level SVG, optionally after inspection overlays have been applied.
#[inline(never)]
pub fn svg_with(
    doc: &Document,
    s: &Selection<'_>,
    mut base: String,
    options: &ReviewDrawOptions,
) -> Result<String, String> {
    options.validate()?;
    let recolor_base = options.dark && options.recolor_base;
    let backdrop = base
        .find("<rect class=\"backdrop\"")
        .map(|start| {
            let end = start + base[start..].find("/>").ok_or("invalid backdrop")? + 2;
            Ok::<_, String>(start..end)
        })
        .transpose()?;
    let existing =
        backdrop.clone().and_then(|range| base[range].split_once("fill=\"")?.1.split_once('"').map(|(v, _)| v));
    let default = if options.dark { "#17191d" } else { "#ffffff" };
    // The caller can supply only a hex color. An existing SVG may use a named fill.
    let paper = options.paper.as_deref().unwrap_or(if recolor_base { default } else { existing.unwrap_or(default) });
    let (overlay, region) = draw(doc, s, options.dark, paper, options.crop);
    let Some(mut b) = region else {
        return if options.crop {
            Err("the selected comment has no drawable marks or located anchor to crop".into())
        } else {
            Ok(base)
        };
    };
    if !options.crop {
        if let Some((_, tail)) = base.split_once("viewBox=\"") {
            let v: Vec<f64> =
                tail.split('"').next().unwrap_or_default().split_whitespace().filter_map(|n| n.parse().ok()).collect();
            if let [x, y, w, h] = v[..] {
                b = union(b, [x, y, x + w, y + h]);
            }
        }
    }
    b = grow(b, if options.crop { 8. * s.level.scale } else { 4. });
    let [x, y, r, t] = b;
    let (w, h) = (r - x, t - y);
    if !b.iter().all(|x| x.is_finite()) || !w.is_finite() || !h.is_finite() || w <= 0. || h <= 0. {
        return Err("invalid comment window".into());
    }
    let rect = format!(r#"<rect class="backdrop" {} fill="{paper}"/>"#, rect(b));
    if recolor_base {
        recolor(&mut base, backdrop.as_ref().map_or(0, |r| r.end));
    }
    if let Some(range) = backdrop {
        base.replace_range(range, &rect);
    } else {
        let start = base.find('>').ok_or("invalid SVG")? + 1;
        base.insert_str(start, &rect);
    }
    attribute(&mut base, "viewBox", &format!("{x} {y} {w} {h}"))?;
    attribute(&mut base, "width", &format!("{:.0}", w.ceil()))?;
    attribute(&mut base, "height", &format!("{:.0}", h.ceil()))?;

    let end = base.find("<g class=\"current-overlays\"").or_else(|| base.rfind("</svg>")).ok_or("invalid SVG")?;
    base.insert_str(end, &overlay);
    Ok(base)
}

#[cfg(test)]
#[test]
fn context_leaves_eight_scene_units_beyond_the_stroke_and_badge() {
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
    // The sketch badge sits 10 pixels to the right of the corner and spans another 12.
    assert!(((b[0] + b[2] - 22.) / s.level.scale - bounds[2] - 8.).abs() < 1e-8);
    assert!((b[0] / s.level.scale - bounds[0] + 8.).abs() < 1e-8);
}
