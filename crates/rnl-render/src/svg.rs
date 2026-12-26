//! The SVG backend: primitives in scene units (y up) to an SVG document (y down). It writes the
//! strokes as the renderer resolved them and decides nothing about how a line looks, and the runs
//! of a text where the renderer laid them out, in the shipped fonts (decision 0009).

use std::fmt::Write;

use rnl_runtime::geom::Pt;
use rnl_runtime::model::LevelView;

use crate::text::{FAMILY, SLANT};
use crate::{Kind, PathSeg, Primitive, RenderOptions, Stroke, TextPrim};

/// The font families of the texts after the shipped one: the same design under the names it is
/// installed by (the full Noto Sans CJK, and Adobe's Source Han Sans), then sans-serif.
const FALLBACK: &str = "Noto Sans CJK SC, Source Han Sans SC, sans-serif";
/// Nothing that changes the advances: no kerning, no ligatures, no trimming of the space between
/// full-width punctuation (which an installed Noto Sans CJK or Source Han Sans would do), and no
/// space added between ideographs and letters.
const TEXT_STYLE: &str =
    "font-kerning:none;font-variant-ligatures:none;text-spacing-trim:space-all;text-autospace:no-autospace";

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            _ => out.push(c),
        }
    }
    out
}

/// The class of a shape's `k`th stroke, from 0: the strokes after the first, such as the narrower
/// one in the colour between the lines of a double line, are `inner`, so that a viewer that colours
/// a selected shape's strokes can leave them as they are.
fn inner(k: usize) -> &'static str {
    if k == 0 {
        ""
    } else {
        " class=\"inner\""
    }
}

struct W {
    s: f64,
}

impl W {
    fn px(&self, p: Pt) -> (f64, f64) {
        (p.0 * self.s, -p.1 * self.s)
    }

    fn d(&self, segs: &[PathSeg]) -> String {
        let mut d = String::new();
        for seg in segs {
            match seg {
                PathSeg::Move(p) => {
                    let (x, y) = self.px(*p);
                    let _ = write!(d, "{}M{x:.2},{y:.2}", if d.is_empty() { "" } else { " " });
                }
                PathSeg::Line(p) => {
                    let (x, y) = self.px(*p);
                    let _ = write!(d, " L{x:.2},{y:.2}");
                }
                PathSeg::Arc { r, large, ccw, to } => {
                    let (x, y) = self.px(*to);
                    // SVG's y points down: counter-clockwise in y-up is sweep-flag 0
                    let _ = write!(
                        d,
                        " A{:.2},{:.2} 0 {} {} {x:.2},{y:.2}",
                        r * self.s,
                        r * self.s,
                        u8::from(*large),
                        u8::from(!*ccw)
                    );
                }
                PathSeg::Cubic(a, b, c) => {
                    let (a, b, c) = (self.px(*a), self.px(*b), self.px(*c));
                    let _ = write!(d, " C{:.2},{:.2} {:.2},{:.2} {:.2},{:.2}", a.0, a.1, b.0, b.1, c.0, c.1);
                }
                PathSeg::Close => d.push_str(" Z"),
            }
        }
        d
    }

    /// A length of a stroke in pixels: as it is when the stroke is in pixels, else times the scale.
    fn len(&self, st: &Stroke, x: f64) -> f64 {
        if st.pixels {
            x
        } else {
            x * self.s
        }
    }

    /// The attributes that draw a stroke. The width is written to 2 decimals, and the dashes and
    /// their offset to as many as they need, at least 1 and at most 6, so that a long dashed line
    /// keeps in step with the primitives' dashes (rounded to a tenth of a pixel, the error of each
    /// period adds up along the line). When `short`, each number has no more decimals than it
    /// needs. What SVG draws when it is not said, butt caps, miter joins and no dash offset, is
    /// left out.
    fn stroke_attrs(&self, st: &Stroke, short: bool) -> String {
        // x to `decimals` decimals, less the zeros at the end after the first `keep` decimals, or
        // all of them when `short`
        let num = |x: f64, decimals: usize, keep: usize| {
            let s = format!("{x:.decimals$}");
            let Some(point) = s.find('.') else { return s };
            let digits = s[point + 1..].trim_end_matches('0').len().max(if short { 0 } else { keep });
            s[..if digits == 0 { point } else { point + 1 + digits }].to_string()
        };
        let dash = |x: f64| num(self.len(st, x), 6, 1);
        let mut a = format!("stroke=\"{}\" stroke-width=\"{}\"", esc(&st.color), num(self.len(st, st.width), 2, 2));
        if st.cap != "butt" {
            let _ = write!(a, " stroke-linecap=\"{}\"", esc(&st.cap));
        }
        if st.join != "miter" {
            let _ = write!(a, " stroke-linejoin=\"{}\"", esc(&st.join));
        }
        if !st.dashes.is_empty() {
            let d: Vec<String> = st.dashes.iter().map(|d| dash(*d)).collect();
            let _ = write!(a, " stroke-dasharray=\"{}\"", d.join(","));
            if st.dash_offset != 0.0 {
                let _ = write!(a, " stroke-dashoffset=\"{}\"", dash(st.dash_offset));
            }
        }
        if st.pixels {
            a.push_str(" vector-effect=\"non-scaling-stroke\"");
        }
        a
    }

    /// The element once for each stroke, first to last, the first with the fill and the others
    /// without; `head` is the element up to its fill. With no stroke, the fill alone.
    fn stroked(&self, head: &str, fill: &Option<String>, strokes: &[Stroke]) -> String {
        if strokes.is_empty() {
            return format!("{head} fill=\"{}\" stroke=\"none\"/>", Self::fill(fill));
        }
        let mut out = String::new();
        for (k, st) in strokes.iter().enumerate() {
            let fill = if k == 0 { Self::fill(fill) } else { "none".into() };
            let _ = write!(out, "{head}{} fill=\"{fill}\" {}/>", inner(k), self.stroke_attrs(st, false));
        }
        out
    }

    fn fill(f: &Option<String>) -> String {
        match f {
            Some(c) => esc(c),
            None => "none".into(),
        }
    }

    fn prim(&self, p: &Primitive) -> String {
        match &p.kind {
            Kind::Path { segs, strokes, fill } => self.stroked(&format!("<path d=\"{}\"", self.d(segs)), fill, strokes),
            Kind::Rect { min, max, strokes, fill } => {
                let (x, y) = self.px((min.0, max.1));
                let head = format!(
                    "<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{:.2}\" height=\"{:.2}\"",
                    (max.0 - min.0) * self.s,
                    (max.1 - min.1) * self.s
                );
                self.stroked(&head, fill, strokes)
            }
            Kind::Circle { c, r, strokes, fill } => {
                let (x, y) = self.px(*c);
                self.stroked(&format!("<circle cx=\"{x:.2}\" cy=\"{y:.2}\" r=\"{:.2}\"", r * self.s), fill, strokes)
            }
            Kind::Ellipse { c, rx, ry, strokes, fill } => {
                let (x, y) = self.px(*c);
                let head =
                    format!("<ellipse cx=\"{x:.2}\" cy=\"{y:.2}\" rx=\"{:.2}\" ry=\"{:.2}\"", rx * self.s, ry * self.s);
                self.stroked(&head, fill, strokes)
            }
            Kind::Flyline { a, b, strokes } => {
                // a line, with no fill and its numbers written short
                let (a, b) = (self.px(*a), self.px(*b));
                let head = format!("<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\"", a.0, a.1, b.0, b.1);
                strokes.iter().map(|st| format!("{head} {}/>", self.stroke_attrs(st, true))).collect()
            }
            Kind::Text(t) => self.text(t),
        }
    }

    /// A text as the renderer laid it out: each run a `text` element at the start of its baseline,
    /// held to its width with textLength, turned a quarter about that point when the text is
    /// vertical, and leaning when italic; the bars as lines. Each element keeps its spaces with an
    /// xml:space of its own: Chrome and WebKit collapse the spaces of a `text` element, those at
    /// its ends included, whatever its ancestors say.
    ///
    /// A run the fonts do not map is drawn in a font of the system's, the browser's choice after the
    /// shipped family, at the middle of its width with text-anchor and with no textLength: its
    /// glyphs are as wide as that font makes them, not stretched or squeezed to the estimate, and
    /// whatever the estimate misses falls to both sides alike.
    fn text(&self, t: &TextPrim) -> String {
        let mut out = String::new();
        if let Some([a, b, c, d, tx, ty]) = t.transform {
            let _ = write!(
                out,
                "<g transform=\"matrix({a:.9} {:.9} {:.9} {d:.9} {:.9} {:.9})\">",
                -c,
                -b,
                tx * self.s,
                -ty * self.s
            );
        }
        let font = match t.font.as_str() {
            "" | "sans-serif" | "serif" => String::new(),
            family => format!(" font-family=\"{}\"", esc(family)),
        };
        for r in &t.runs {
            let (x, y) = self.px(r.at);
            let mut turn = Vec::new();
            if t.vertical {
                turn.push(format!("rotate(-90 {x:.2} {y:.2})"));
            }
            if r.italic {
                // a point h above the baseline moves forward by SLANT·h
                turn.push(format!("matrix(1 0 {:.2} 1 {:.2} 0)", -SLANT, SLANT * y));
            }
            // along the baseline before turning, so the transform is the same either way
            let (x, fit) = if r.fallback {
                (x + r.width * self.s / 2.0, " text-anchor=\"middle\"".to_string())
            } else {
                (x, format!(" textLength=\"{:.2}\" lengthAdjust=\"spacingAndGlyphs\"", r.width * self.s))
            };
            let _ = write!(
                out,
                "<text x=\"{x:.2}\" y=\"{y:.2}\" font-size=\"{:.2}\"{font}{}{}{fit} fill=\"{}\" xml:space=\"preserve\">{}</text>",
                r.size * self.s,
                if r.bold { " font-weight=\"bold\"" } else { "" },
                if turn.is_empty() { String::new() } else { format!(" transform=\"{}\"", turn.join(" ")) },
                esc(&t.color),
                esc(&r.text)
            );
        }
        for b in &t.bars {
            let (a, c) = (self.px(b.a), self.px(b.b));
            let _ = write!(
                out,
                "<line x1=\"{:.2}\" y1=\"{:.2}\" x2=\"{:.2}\" y2=\"{:.2}\" {}/>",
                a.0,
                a.1,
                c.0,
                c.1,
                self.stroke_attrs(&b.stroke, false)
            );
        }
        if t.transform.is_some() {
            out.push_str("</g>");
        }
        out
    }
}

/// Write primitives as an SVG document framing everything drawn, with a margin.
pub fn svg_document(prims: &[Primitive], o: &RenderOptions) -> String {
    let w = W { s: o.scale };
    if prims.is_empty() {
        return "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"60\"><text x=\"10\" y=\"30\" font-size=\"12\" fill=\"#888\">(nothing is drawn)</text></svg>".into();
    }
    let pad = 2.5;
    let x0 = prims.iter().map(|p| p.bbox[0]).fold(f64::MAX, f64::min) - pad;
    let y0 = prims.iter().map(|p| p.bbox[1]).fold(f64::MAX, f64::min) - pad;
    let x1 = prims.iter().map(|p| p.bbox[2]).fold(f64::MIN, f64::max) + pad;
    let y1 = prims.iter().map(|p| p.bbox[3]).fold(f64::MIN, f64::max) + pad;
    let (vw, vh) = ((x1 - x0) * o.scale, (y1 - y0) * o.scale);
    // texts in the shipped family, or one with the same metrics, with nothing that changes the
    // advances
    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{vw:.0}\" height=\"{vh:.0}\" viewBox=\"{:.2} {:.2} {vw:.2} {vh:.2}\" font-family=\"{FAMILY}, {FALLBACK}\" style=\"{TEXT_STYLE}\">",
        x0 * o.scale,
        -y1 * o.scale
    );
    let _ = write!(
        s,
        "\n<rect class=\"backdrop\" x=\"{:.2}\" y=\"{:.2}\" width=\"{vw:.2}\" height=\"{vh:.2}\" fill=\"#ffffff\"/>",
        x0 * o.scale,
        -y1 * o.scale
    );
    for p in prims {
        s.push('\n');
        if matches!(p.kind, Kind::Flyline { .. }) {
            // a flyline is an object of its own, found by its id as the other groups are, which
            // a viewer can hide by its class
            let _ = write!(s, "<g data-id=\"{}\" class=\"flyline\">{}</g>", esc(&p.owner), w.prim(p));
        } else if p.owner.is_empty() {
            s.push_str(&w.prim(p));
        } else {
            let _ = write!(s, "<g data-id=\"{}\">{}</g>", esc(&p.owner), w.prim(p));
        }
    }
    s.push_str("\n</svg>\n");
    s
}

/// The size of a net name in the pixels of the SVG, and its colour and halo's, as a viewer writes
/// them (View > Show Net Names).
const NET_NAME_SIZE: f64 = 11.0;
const NET_NAME_INK: &str = "#6b6b6b";
const NET_NAME_HALO: &str = "#ffffff";

/// `svg`, an SVG document of the level `lv` drawn at `scale` (by [`svg_document`], or a viewer's
/// document built from it), with the name of each connected part of every net written over it
/// (`LevelView::net_labels`): a group of class "net-labels" below comments and currents, each name
/// centred on its place, grey, with a halo of the paper's white so that it reads over the lines
/// under it, in the drawing's font, at one size in the SVG's pixels.
pub fn with_net_names(svg: &str, lv: &LevelView, scale: f64) -> String {
    if lv.net_labels.is_empty() {
        return svg.to_string();
    }
    let Some(end) = svg.rfind("</svg>") else { return svg.to_string() };
    let end = [r#"<g class="comment-marks""#, r#"<g class="current-overlays""#]
        .iter()
        .filter_map(|prefix| svg[..end].find(prefix))
        .min()
        .unwrap_or(end);
    let mut g = String::from("<g class=\"net-labels\" pointer-events=\"none\">");
    for l in &lv.net_labels {
        let _ = write!(
            g,
            "<text x=\"{:.2}\" y=\"{:.2}\" text-anchor=\"middle\" dominant-baseline=\"central\" font-size=\"{NET_NAME_SIZE}\" fill=\"{NET_NAME_INK}\" stroke=\"{NET_NAME_HALO}\" stroke-width=\"3\" stroke-linejoin=\"round\" paint-order=\"stroke\">{}</text>",
            l.at.0 * scale,
            -l.at.1 * scale,
            esc(&l.net)
        );
    }
    g.push_str("</g>\n");
    format!("{}{g}{}", &svg[..end], &svg[end..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TextRun;

    fn text(font: &str) -> TextPrim {
        TextPrim {
            anchor: (1.0, 2.0),
            lines: Vec::new(),
            size: 2.0,
            color: "#102030".into(),
            font: font.into(),
            bold: false,
            italic: false,
            halign: "start".into(),
            valign: "baseline".into(),
            vertical: false,
            transform: None,
            runs: vec![TextRun {
                text: "A<&\"'".into(),
                at: (1.0, 2.0),
                size: 2.0,
                width: 3.25,
                bold: false,
                italic: false,
                fallback: false,
            }],
            bars: Vec::new(),
        }
    }

    #[test]
    fn font_hints_are_written_and_xml_escaped_on_every_run() {
        let mut t = text("A & <B> \"C\" 'D', monospace");
        t.runs.push(TextRun { fallback: true, ..t.runs[0].clone() });
        let svg = W { s: 14.0 }.text(&t);
        assert_eq!(svg.matches(" font-family=\"A &amp; &lt;B&gt; &quot;C&quot; &#x27;D&#x27;, monospace\"").count(), 2);
        assert!(svg.contains(" textLength=\"45.50\""));
        assert!(svg.contains(" text-anchor=\"middle\""));
        assert!(svg.contains("A&lt;&amp;&quot;&#x27;</text>"));
    }

    #[test]
    fn default_and_generic_font_svg_bytes_are_unchanged() {
        // The pre-font-hint SVG, including attribute order, precision and text escaping.
        let expected = "<text x=\"14.00\" y=\"-28.00\" font-size=\"28.00\" textLength=\"45.50\" lengthAdjust=\"spacingAndGlyphs\" fill=\"#102030\" xml:space=\"preserve\">A&lt;&amp;&quot;&#x27;</text>";
        for font in ["", "sans-serif", "serif"] {
            assert_eq!(W { s: 14.0 }.text(&text(font)).as_bytes(), expected.as_bytes(), "{font}");
        }
    }
}
