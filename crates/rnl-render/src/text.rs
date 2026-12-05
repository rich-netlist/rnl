//! Text laid out with the metrics of the fonts shipped with the core (decision 0009): Noto Sans SC,
//! Regular and Bold. `fonts/noto-sans-sc.metrics`, which `scripts/fonts.py metrics` writes from the
//! fonts, holds what the layout needs of them: the units per em, the ascender, descender and line
//! gap, the top of the em box, and the advance of every character they map.
//!
//! A run is as wide as the sum of its characters' advances, with no kerning, ligatures or other
//! shaping, so a frontend that draws each run from its start in the same face draws the text as it
//! is laid out. A style's font (9.3) is a hint; a monospace hint estimates ASCII at a fixed advance.
//!
//! What the fonts do not map, a frontend draws in a font of the system's, whose advances the core
//! cannot know. Such characters make runs of their own, with their marks, joiners and selectors
//! (`split`), and each such run is as wide as an estimate by the classes of its grapheme clusters
//! (`estimate`), which a frontend centres the run on.

use std::cell::RefCell;
use std::collections::HashMap;

use rnl_runtime::geom::Pt;
use rnl_runtime::markup::{Run, RunStyle};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::{Stroke, TextBar, TextPrim, TextRun};

/// The metrics file, laid out as `scripts/fonts.py` says: a header, the metrics of each face, and
/// the runs of code points with their advances in each face.
const METRICS: &[u8] = include_bytes!("../fonts/noto-sans-sc.metrics");
/// Where the faces' metrics start, and how many bytes each face's take.
const FACES_AT: usize = 8;
const FACE_LEN: usize = 12;

/// The family of the shipped fonts.
pub const FAMILY: &str = "Noto Sans SC";

/// Each level of sub- or superscript (13.6) is this much of the size of the level next to it
/// towards 0, with its baseline `RAISE` times that size above it or `DROP` times it below.
const SCRIPT: f64 = 0.7;
const RAISE: f64 = 0.35;
const DROP: f64 = 0.15;
/// A fraction (13.6): the numerator and the denominator are `FRAC_SIZE` of its size, centred on
/// the fraction, which is as wide as the wider of them and `FRAC_SPACE` of its size. The middle of
/// its bar is at the middle of the em box, and the bar `BAR_INSET` of the size short of each end.
/// The numerator sits as low, and the denominator as high, as keeps the em boxes of their runs, and
/// their overlines, `FRAC_CLEAR` of the size from the middle of the bar; since the ideographs fill
/// the em box, they keep clear of the bar as letters do.
const FRAC_SIZE: f64 = 0.8;
const FRAC_SPACE: f64 = 0.15;
const BAR_INSET: f64 = 0.06;
const FRAC_CLEAR: f64 = 0.1;
/// The middle of an overline is this much of its run's size above the top of the em box, clear of
/// the ideographs.
const OVER: f64 = 0.06;
/// A fraction's bar and an overline are this much of their size wide, but at least `LEAST_BAR`
/// pixels.
const BAR: f64 = 0.06;
const LEAST_BAR: f64 = 0.8;
/// An italic run, which has no face of its own, leans: a point of a glyph moves forward along the
/// baseline by this much of its height above it (about 14°, as browsers slant a face).
pub const SLANT: f64 = 0.25;
/// A grapheme cluster the fonts do not map is taken to be as wide as a character of its class, by
/// the columns Unicode's East Asian Width (UAX #11) gives it: none, as a combining mark or a zero
/// width space alone, 0; one, a narrow character, `NARROW` em; two or more, a wide or full-width
/// character, such as a hangul syllable or an emoji with its selectors, modifiers and joiners, 1 em.
const NARROW: f64 = 0.55;
/// ASCII advance of Lucida Console Regular 5.01 (Windows lucon.ttf): hmtx gives 1234 units for
/// U+0020..U+007E, and head.unitsPerEm is 2048. An estimate for any monospace font hint, independent
/// of installed fonts; other characters keep the shipped metrics or the fallback estimate.
const MONOSPACE_ADVANCE_EM: f64 = 1234.0 / 2048.0;

fn u16_at(k: usize) -> u16 {
    u16::from_le_bytes([METRICS[k], METRICS[k + 1]])
}

fn u32_at(k: usize) -> u32 {
    u32::from_le_bytes([METRICS[k], METRICS[k + 1], METRICS[k + 2], METRICS[k + 3]])
}

fn faces() -> usize {
    usize::from(u16_at(6))
}

/// Where the runs start, and how many bytes each takes.
fn runs_at() -> usize {
    FACES_AT + FACE_LEN * faces() + 4
}

fn run_len() -> usize {
    6 + 2 * faces()
}

/// Where the run that holds a character starts, when the fonts map it.
fn find(c: char) -> Option<usize> {
    let (at, len) = (runs_at(), run_len());
    let first = |k: usize| u32_at(at + len * k);
    let cp = u32::from(c);
    // the runs that start at or before the character
    let (mut lo, mut hi) = (0, u32_at(at - 4) as usize);
    while lo < hi {
        let mid = (lo + hi) / 2;
        if first(mid) <= cp {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    let k = lo.checked_sub(1)?;
    (cp - first(k) < u32::from(u16_at(at + len * k + 4))).then_some(at + len * k)
}

/// Whether the fonts map a character; their faces map the same ones.
fn maps(c: char) -> bool {
    find(c).is_some()
}

/// A text in parts where the fonts' cover changes, each with whether the fonts do not map it. The
/// parts are whole grapheme clusters (UAX #29), the characters a reader takes as one, so that a
/// character keeps its combining marks, joiners and selectors: a cluster is in the fonts when they
/// map all its characters. An empty text is one empty part.
fn split(text: &str) -> Vec<(&str, bool)> {
    let mut parts = Vec::new();
    let (mut start, mut last) = (0, false);
    for (at, cluster) in text.grapheme_indices(true) {
        let fallback = !cluster.chars().all(maps);
        if fallback != last && at > start {
            parts.push((&text[start..at], last));
            start = at;
        }
        last = fallback;
    }
    parts.push((&text[start..], last));
    parts
}

/// The width in em of grapheme clusters the fonts do not map, which a frontend draws in a font of
/// the system's: each as wide as a character of its class (`NARROW`). The columns are those the
/// unicode-width crate gives a string, in which an emoji sequence, with its joiners, modifiers or a
/// selector of the emoji presentation, is as wide as one emoji.
fn estimate(s: &str) -> f64 {
    s.graphemes(true)
        .map(|cluster| match cluster.width() {
            0 => 0.0,
            1 => NARROW,
            _ => 1.0,
        })
        .sum()
}

/// A face of the shipped family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Face(usize);

impl Face {
    pub const REGULAR: Face = Face(0);
    pub const BOLD: Face = Face(1);

    pub fn of(bold: bool) -> Face {
        if bold {
            Face::BOLD
        } else {
            Face::REGULAR
        }
    }

    /// The face's `k`th metric: the units per em, the ascender, the descender, the line gap, the
    /// top of the em box and the advance of .notdef.
    fn metric(self, k: usize) -> i64 {
        let at = FACES_AT + FACE_LEN * self.0 + 2 * k;
        let x = u16_at(at);
        if k == 0 || k == 5 {
            i64::from(x)
        } else {
            i64::from(x as i16)
        }
    }

    fn em(self, units: i64) -> f64 {
        units as f64 / self.metric(0) as f64
    }

    /// How far the face's lines reach above the baseline, in em (hhea).
    pub fn ascender(self) -> f64 {
        self.em(self.metric(1))
    }

    /// How far they reach below it, in em, as a negative number.
    pub fn descender(self) -> f64 {
        self.em(self.metric(2))
    }

    /// How far apart the baselines of lines are, in em: the ascender less the descender, and the
    /// line gap.
    pub fn line_height(self) -> f64 {
        self.em(self.metric(1) - self.metric(2) + self.metric(3))
    }

    /// The em box, in em, from its bottom to its top (OS/2 sTypoAscender) 1 em above it: the
    /// square the ideographs are drawn in.
    pub fn em_box(self) -> (f64, f64) {
        let top = self.em(self.metric(4));
        (top - 1.0, top)
    }

    /// The advance of a character the fonts map, in units.
    fn units(self, c: char) -> Option<i64> {
        find(c).map(|run| i64::from(u16_at(run + 6 + 2 * self.0)))
    }

    /// The advance of a character in em, or none when the fonts do not map it.
    pub fn advance(self, c: char) -> Option<f64> {
        self.units(c).map(|units| self.em(units))
    }

    /// The width in em of a part of a text (`split`): the sum of its characters' advances, or the
    /// estimate of its clusters when the fonts do not map them.
    fn part_width(self, part: &str, fallback: bool) -> f64 {
        if fallback {
            estimate(part)
        } else {
            self.em(part.chars().filter_map(|c| self.units(c)).sum())
        }
    }

    /// The width of a string in em as it is laid out: the sum of its characters' advances, where the
    /// fonts map them, and of the estimates of the other grapheme clusters.
    pub fn width(self, s: &str) -> f64 {
        split(s).into_iter().map(|(part, fallback)| self.part_width(part, fallback)).sum()
    }
}

/// The size and the baseline's shift of a run `level` levels away from where its size is `s`.
fn script(level: i32, s: f64) -> (f64, f64) {
    let (mut size, mut shift) = (s, 0.0);
    for _ in 0..level.unsigned_abs() {
        shift += if level > 0 { RAISE * size } else { -DROP * size };
        size *= SCRIPT;
    }
    (size, shift)
}

/// A run in the text's own frame: `u` along the lines from the anchor, `v` across them, up.
struct Piece {
    text: String,
    u: f64,
    v: f64,
    size: f64,
    width: f64,
    bold: bool,
    italic: bool,
    /// Not mapped by the fonts, and as wide as estimated.
    fallback: bool,
}

/// A straight stroke in the text's frame, `width` wide.
struct Bar {
    u0: f64,
    u1: f64,
    v0: f64,
    v1: f64,
    width: f64,
}

/// A fraction laid out in its own frame, from its start on its baseline.
struct Frac {
    /// The size of the numerator and the denominator, and the level their levels count from.
    small: f64,
    base: i32,
    /// The widths of the numerator, the denominator and the fraction.
    num_width: f64,
    den_width: f64,
    width: f64,
    /// How far above the fraction's baseline the numerator's and the denominator's baselines are,
    /// and the middle of the bar.
    num: f64,
    den: f64,
    bar: f64,
    /// How far below and above its baseline the em boxes and overlines of its runs reach.
    reach: (f64, f64),
}

/// A radical sized to enclose its radicand, including nested scripts and fractions.
struct Root {
    bottom: f64,
    inner: f64,
    width: f64,
    bar: f64,
    reach: (f64, f64),
}

/// A list of runs measured where its levels count from a level and its size is a size: where the
/// list is, its length, the level and the size's bits.
type Measure = (usize, usize, i32, u64);

struct Lay {
    bold: bool,
    italic: bool,
    mono: bool,
    /// The least width of a bar, in scene units.
    least: f64,
    pieces: Vec<Piece>,
    bars: Vec<Bar>,
    /// The widths and reaches of the numerators, denominators and radicands, each measured once. A
    /// fraction or a root is measured with what it holds, by each fraction or root around it and
    /// again where it is placed: without these, a list nested `d` deep is measured some `d²` times.
    widths: RefCell<HashMap<Measure, f64>>,
    reaches: RefCell<HashMap<Measure, (f64, f64)>>,
}

fn measure(runs: &[Run], base: i32, s: f64) -> Measure {
    #[cfg(test)]
    MEASURED.with(|m| m.set(m.get() + 1));
    (runs.as_ptr() as usize, runs.len(), base, s.to_bits())
}

#[cfg(test)]
thread_local! {
    /// How many times this thread looked for a measure of a list of runs.
    static MEASURED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Lay {
    fn face(&self, bold: bool) -> Face {
        Face::of(self.bold || bold)
    }

    fn bar(&self, size: f64) -> f64 {
        (BAR * size).max(self.least)
    }

    /// The parts of the text of a run (`split`) in `face` and of size `size`, each with whether the
    /// fonts do not map it and its width.
    fn parts(face: Face, text: &str, size: f64, mono: bool) -> impl Iterator<Item = (&str, bool, f64)> {
        split(text).into_iter().map(move |(part, fallback)| {
            let em = if mono && !fallback {
                part.chars()
                    .filter_map(|c| if c.is_ascii() { Some(MONOSPACE_ADVANCE_EM) } else { face.advance(c) })
                    .sum()
            } else {
                face.part_width(part, fallback)
            };
            (part, fallback, em * size)
        })
    }

    /// The width of runs whose levels count from `base`, where the size is `s`.
    fn width(&self, runs: &[Run], base: i32, s: f64) -> f64 {
        let key = measure(runs, base, s);
        if let Some(&w) = self.widths.borrow().get(&key) {
            return w;
        }
        let w = runs
            .iter()
            .map(|r| match r {
                Run::Text { text, style } => {
                    let (size, _) = script(i32::from(style.level) - base, s);
                    Self::parts(self.face(style.bold), text, size, self.mono).map(|(_, _, width)| width).sum::<f64>()
                }
                Run::Sqrt { radicand, style } => {
                    let (size, _) = script(i32::from(style.level) - base, s);
                    self.width(radicand, i32::from(style.level), size) + (0.7 + BAR_INSET) * size
                }
                Run::Frac { num, den, style } => {
                    let (size, _) = script(i32::from(style.level) - base, s);
                    let small = size * FRAC_SIZE;
                    let base = i32::from(style.level);
                    self.width(num, base, small).max(self.width(den, base, small)) + FRAC_SPACE * size
                }
            })
            .sum();
        self.widths.borrow_mut().insert(key, w);
        w
    }

    /// How far above the baseline of a run of size `size` in `face` the middle of its overline is.
    fn overline(face: Face, size: f64) -> f64 {
        (face.em_box().1 + OVER) * size
    }

    fn root(&self, radicand: &[Run], style: &RunStyle, size: f64) -> Root {
        let base = i32::from(style.level);
        let (lo, hi) = self.reach(radicand, base, size);
        let bar = hi + FRAC_CLEAR * size;
        // Draw the radical with the same strokes as its bar. Scaling a font glyph creates a
        // seam where its own short bar meets ours, and changes with fallback fonts.
        let inner = 0.7 * size;
        Root {
            bottom: lo,
            inner,
            width: inner + self.width(radicand, base, size) + BAR_INSET * size,
            bar,
            reach: (lo - self.bar(size) / 2.0, bar + self.bar(size) / 2.0),
        }
    }

    /// Lay out a fraction of size `size` in `style`.
    fn frac(&self, num: &[Run], den: &[Run], style: &RunStyle, size: f64) -> Frac {
        let (small, base) = (size * FRAC_SIZE, i32::from(style.level));
        let (num_width, den_width) = (self.width(num, base, small), self.width(den, base, small));
        let (bottom, top) = self.face(style.bold).em_box();
        let bar = (bottom + top) / 2.0 * size;
        let (num_reach, den_reach) = (self.reach(num, base, small), self.reach(den, base, small));
        let (num, den) = (bar + FRAC_CLEAR * size - num_reach.0, bar - FRAC_CLEAR * size - den_reach.1);
        Frac {
            small,
            base,
            num_width,
            den_width,
            width: num_width.max(den_width) + FRAC_SPACE * size,
            num,
            den,
            bar,
            reach: (den + den_reach.0, num + num_reach.1),
        }
    }

    /// How far below and above the baseline the em boxes of runs whose levels count from `base`,
    /// where the size is `s`, and their overlines reach: at least as far as an em box of size `s`.
    fn reach(&self, runs: &[Run], base: i32, s: f64) -> (f64, f64) {
        let key = measure(runs, base, s);
        if let Some(&r) = self.reaches.borrow().get(&key) {
            return r;
        }
        let (bottom, top) = self.face(false).em_box();
        let reach = runs.iter().fold((bottom * s, top * s), |(lo, hi), r| {
            let (l, h) = match r {
                Run::Text { style, .. } => {
                    let (size, shift) = script(i32::from(style.level) - base, s);
                    let face = self.face(style.bold);
                    let (bottom, top) = face.em_box();
                    let top =
                        if style.overline { Self::overline(face, size) + self.bar(size) / 2.0 } else { top * size };
                    (shift + bottom * size, shift + top)
                }
                Run::Sqrt { radicand, style } => {
                    let (size, shift) = script(i32::from(style.level) - base, s);
                    let r = self.root(radicand, style, size);
                    (shift + r.reach.0, shift + r.reach.1)
                }
                Run::Frac { num, den, style } => {
                    let (size, shift) = script(i32::from(style.level) - base, s);
                    let f = self.frac(num, den, style, size);
                    (shift + f.reach.0, shift + f.reach.1)
                }
            };
            (lo.min(l), hi.max(h))
        });
        self.reaches.borrow_mut().insert(key, reach);
        reach
    }

    /// Place runs whose levels count from `base`, where the size is `s`, from `u` on the baseline
    /// `v`; gives where the next run starts.
    fn place(&mut self, runs: &[Run], base: i32, mut u: f64, v: f64, s: f64) -> f64 {
        for r in runs {
            match r {
                Run::Text { text, style } => {
                    let (size, shift) = script(i32::from(style.level) - base, s);
                    let face = self.face(style.bold);
                    let (bold, italic) = (self.bold || style.bold, !style.upright && (self.italic || style.italic));
                    let start = u;
                    for (part, fallback, width) in Self::parts(face, text, size, self.mono) {
                        let text = part.to_string();
                        self.pieces.push(Piece { text, u, v: v + shift, size, width, bold, italic, fallback });
                        u += width;
                    }
                    if style.overline {
                        let at = v + shift + Self::overline(face, size);
                        self.bars.push(Bar { u0: start, u1: u, v0: at, v1: at, width: self.bar(size) });
                    }
                }
                Run::Sqrt { radicand, style } => {
                    let (size, shift) = script(i32::from(style.level) - base, s);
                    let root = self.root(radicand, style, size);
                    self.place(radicand, i32::from(style.level), u + root.inner, v + shift, size);
                    let points = [
                        (u, v + shift + root.bottom + 0.22 * size),
                        (u + 0.12 * size, v + shift + root.bottom + 0.34 * size),
                        (u + 0.27 * size, v + shift + root.bottom),
                        (u + root.inner - BAR_INSET * size, v + shift + root.bar),
                        (u + root.width, v + shift + root.bar),
                    ];
                    for pair in points.windows(2) {
                        self.bars.push(Bar {
                            u0: pair[0].0,
                            v0: pair[0].1,
                            u1: pair[1].0,
                            v1: pair[1].1,
                            width: self.bar(size),
                        });
                    }
                    u += root.width;
                }
                Run::Frac { num, den, style } => {
                    let (size, shift) = script(i32::from(style.level) - base, s);
                    let (v, f) = (v + shift, self.frac(num, den, style, size));
                    self.place(num, f.base, u + (f.width - f.num_width) / 2.0, v + f.num, f.small);
                    let bar = Bar {
                        u0: u + BAR_INSET * size,
                        u1: u + f.width - BAR_INSET * size,
                        v0: v + f.bar,
                        v1: v + f.bar,
                        width: self.bar(size),
                    };
                    self.bars.push(bar);
                    self.place(den, f.base, u + (f.width - f.den_width) / 2.0, v + f.den, f.small);
                    u += f.width;
                }
            }
        }
        u
    }
}

/// Reflect the complete baseline box around its anchor while keeping all glyphs upright.
/// Translation preserves the reading order of lines, scripts and fractions (9.2.5).
pub fn lay_out_reflected_baseline(t: &mut TextPrim, scale: f64) -> [f64; 4] {
    let mut bounds = lay_out(t, scale);
    if t.valign != "baseline" {
        return bounds;
    }
    let axis = if t.vertical { 0 } else { 1 };
    let anchor = if t.vertical { t.anchor.0 } else { t.anchor.1 };
    let offset = 2.0 * anchor - bounds[axis] - bounds[axis + 2];
    let shift = |p: &mut Pt| {
        if axis == 0 {
            p.0 += offset;
        } else {
            p.1 += offset;
        }
    };
    for run in &mut t.runs {
        shift(&mut run.at);
    }
    for bar in &mut t.bars {
        shift(&mut bar.a);
        shift(&mut bar.b);
    }
    bounds[axis] += offset;
    bounds[axis + 2] += offset;
    bounds
}

/// Lay out a text (9.2.5, 13.6): its runs and bars, from its lines, size, faces, alignment and
/// direction, with the bars at least `LEAST_BAR` pixels wide at `scale` pixels per scene unit.
/// Gives the box they cover, each run from the ascender to the descender of its face.
///
/// The lines are the face's line height apart. The anchor is on the first line's baseline, or at
/// the first line's ascender ("top"), at the last line's descender ("bottom"), or halfway between
/// them ("middle", and any other alignment); along the lines, at their start, middle or end.
pub fn lay_out(t: &mut TextPrim, scale: f64) -> [f64; 4] {
    let face = Face::of(t.bold);
    let s = t.size;
    let mut lay = Lay {
        bold: t.bold,
        italic: t.italic,
        mono: t.font.to_ascii_lowercase().contains("monospace"),
        least: LEAST_BAR / scale,
        pieces: Vec::new(),
        bars: Vec::new(),
        widths: RefCell::default(),
        reaches: RefCell::default(),
    };
    let n = t.lines.len() as f64;
    let pitch = face.line_height() * s;
    let first = match t.valign.as_str() {
        "baseline" => 0.0,
        "top" => -face.ascender() * s,
        "bottom" => (n - 1.0) * pitch - face.descender() * s,
        _ => ((n - 1.0) * pitch - (face.ascender() + face.descender()) * s) / 2.0,
    };
    for (k, line) in t.lines.iter().enumerate() {
        let (pieces, bars) = (lay.pieces.len(), lay.bars.len());
        let w = lay.place(line, 0, 0.0, first - k as f64 * pitch, s);
        let du = match t.halign.as_str() {
            "middle" => -w / 2.0,
            "end" => -w,
            _ => 0.0,
        };
        for p in &mut lay.pieces[pieces..] {
            p.u += du;
        }
        for b in &mut lay.bars[bars..] {
            b.u0 += du;
            b.u1 += du;
        }
    }
    // the text's frame in the scene: a vertical text reads up, its glyphs' tops to the left
    let (a, vertical) = (t.anchor, t.vertical);
    let at = |u: f64, v: f64| -> Pt {
        if vertical {
            (a.0 - v, a.1 + u)
        } else {
            (a.0 + u, a.1 + v)
        }
    };
    let mut bbox = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    let mut cover = |u0: f64, v0: f64, u1: f64, v1: f64| {
        for p in [at(u0, v0), at(u1, v1)] {
            bbox = [bbox[0].min(p.0), bbox[1].min(p.1), bbox[2].max(p.0), bbox[3].max(p.1)];
        }
    };
    for p in &lay.pieces {
        let f = Face::of(p.bold);
        let (lo, hi) = (f.descender() * p.size, f.ascender() * p.size);
        let lean = if p.italic { SLANT } else { 0.0 };
        cover(p.u + lean * lo, p.v + lo, p.u + p.width + lean * hi, p.v + hi);
    }
    for b in &lay.bars {
        let pad = if b.v0 == b.v1 { 0.0 } else { b.width / 2.0 };
        cover(
            b.u0.min(b.u1) - pad,
            b.v0.min(b.v1) - b.width / 2.0,
            b.u0.max(b.u1) + pad,
            b.v0.max(b.v1) + b.width / 2.0,
        );
    }
    if lay.pieces.is_empty() && lay.bars.is_empty() {
        bbox = [a.0, a.1, a.0, a.1];
    }
    t.runs = lay
        .pieces
        .into_iter()
        .map(|p| TextRun {
            at: at(p.u, p.v),
            text: p.text,
            size: p.size,
            width: p.width,
            bold: p.bold,
            italic: p.italic,
            fallback: p.fallback,
        })
        .collect();
    t.bars = lay
        .bars
        .iter()
        .map(|b| TextBar {
            a: at(b.u0, b.v0),
            b: at(b.u1, b.v1),
            stroke: Stroke {
                color: t.color.clone(),
                width: b.width,
                pixels: false,
                dashes: Vec::new(),
                dash_offset: 0.0,
                cap: "butt".into(),
                join: "miter".into(),
            },
        })
        .collect();
    bbox
}

#[cfg(test)]
mod tests {
    use super::*;
    use rnl_runtime::markup;

    #[track_caller]
    fn close(got: &[f64], want: &[f64]) {
        assert!(
            got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-12),
            "{got:?} {want:?}"
        );
    }

    #[test]
    fn the_metrics_are_those_of_noto_sans_sc() {
        assert_eq!(&METRICS[..4], b"RNLM");
        assert_eq!((u16_at(4), faces()), (1, 2));
        assert_eq!(METRICS.len(), runs_at() + run_len() * u32_at(runs_at() - 4) as usize);
        for face in [Face::REGULAR, Face::BOLD] {
            assert_eq!((face.metric(0), face.ascender(), face.descender()), (1000, 1.16, -0.288));
            assert_eq!((face.line_height(), face.em_box()), (1.448, (-0.12, 0.88)));
            // an ideograph and the last character the fonts map; characters they do not map, for
            // which they have a .notdef glyph 1 em wide
            assert_eq!(['中', '\u{3106C}'].map(|c| face.advance(c)), [Some(1.0); 2]);
            assert_eq!(['\u{1F}', '\t', '\u{10FFFF}', '\u{D55C}'].map(|c| face.advance(c)), [None; 4]);
            assert_eq!(face.metric(5), 1000);
            // a combining mark
            assert_eq!(face.advance('\u{301}'), Some(0.0));
        }
        let (r, b) = (Face::REGULAR, Face::BOLD);
        // the first character the fonts map, letters and the minus sign
        assert_eq!([' ', 'a', 'M', '−'].map(|c| r.advance(c)), [0.224, 0.563, 0.812, 0.555].map(Some));
        assert_eq!([' ', 'a', 'M', '−'].map(|c| b.advance(c)), [0.227, 0.591, 0.853, 0.59].map(Some));
        assert_eq!((r.width("VDD"), b.width("VDD"), r.width("")), (1.951, 2.047, 0.0));
    }

    #[test]
    fn what_the_fonts_do_not_map_is_split_off_and_estimated() {
        let one = |s: &str, fallback: bool| assert_eq!(split(s), [(s, fallback)], "{s}");
        // Latin, Greek and hanzi, with the combining marks the fonts map, are the fonts'
        for s in ["VDD", "10 k\u{3A9}", "\u{7535}\u{963B} R1", "x\u{301}", "\u{26A0}", ""] {
            one(s, false);
        }
        // hangul syllables and emoji are wide, 1 em
        let (hangul, resistor) = ("\u{D55C}\u{AE00}", "\u{C800}\u{D56D}");
        let text = format!("[{hangul} {resistor}]");
        assert_eq!(split(&text), [("[", false), (hangul, true), (" ", false), (resistor, true), ("]", false)]);
        close(&[estimate(hangul), estimate("\u{1F600}"), estimate("\u{26A1}")], &[2.0, 1.0, 1.0]);
        // an emoji sequence is one cluster, as wide as one emoji: with joiners, a skin tone, the
        // selector of the emoji presentation, which takes the warning sign the fonts map with it,
        // a keycap, and a flag
        let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";
        for s in [family, "\u{1F44D}\u{1F3FD}", "\u{26A0}\u{FE0F}", "1\u{FE0F}\u{20E3}", "\u{1F1E8}\u{1F1F3}"] {
            one(s, true);
            close(&[estimate(s)], &[1.0]);
        }
        // a combining mark the fonts do not map takes its letter along, a narrow cluster; alone, a
        // mark or a zero width space has no width
        assert_eq!(split("ax\u{302}b"), [("a", false), ("x\u{302}", true), ("b", false)]);
        close(&[estimate("x\u{302}"), estimate("\u{20D7}"), estimate("\u{200B}")], &[0.55, 0.0, 0.0]);
        // Arabic letter by letter, narrow, joined or not
        let arabic = "\u{645}\u{642}\u{627}\u{648}\u{645}\u{629}";
        one(arabic, true);
        close(&[estimate(arabic), estimate("\u{644}\u{627}")], &[6.0 * 0.55, 2.0 * 0.55]);
        // Devanagari by clusters: a consonant alone narrow, and with a vowel sign or in a conjunct
        // a cluster of two columns or more, 1 em
        let (ka, ki, ksha) = ("\u{915}", "\u{915}\u{93F}", "\u{915}\u{94D}\u{937}");
        let hindi = "\u{939}\u{93F}\u{928}\u{94D}\u{926}\u{940}";
        close(&[estimate(ka), estimate(ki), estimate(ksha), estimate(hindi)], &[0.55, 1.0, 1.0, 2.0]);
        // a Latin letter the fonts do not map, narrow
        close(&[estimate("\u{1E9E}")], &[0.55]);
        // a run of both: the fonts' advances, and the estimates
        let (mapped, unmapped) = ("R = 10 k\u{3A9} ", format!("{family}\u{26A1}"));
        let text = format!("{mapped}{unmapped}");
        assert_eq!(split(&text), [(mapped, false), (unmapped.as_str(), true)]);
        for face in [Face::REGULAR, Face::BOLD] {
            let units: i64 = mapped.chars().map(|c| face.units(c).unwrap()).sum();
            close(&[face.width(mapped), face.width(&text)], &[face.em(units), face.em(units) + 2.0]);
        }
    }

    fn text(lines: &str, halign: &str, valign: &str, vertical: bool) -> (TextPrim, [f64; 4]) {
        let mut t = TextPrim {
            anchor: (10.0, 20.0),
            lines: markup::parse(lines),
            size: 2.0,
            color: "#102030".into(),
            font: "serif".into(),
            bold: false,
            italic: false,
            halign: halign.into(),
            valign: valign.into(),
            vertical,
            transform: None,
            runs: Vec::new(),
            bars: Vec::new(),
        };
        let bbox = lay_out(&mut t, 14.0);
        (t, bbox)
    }

    #[test]
    fn monospace_ascii_uses_a_fixed_advance_and_preserves_non_ascii_metrics() {
        let ascii: String = (' '..='~').collect();
        for bold in [false, true] {
            let face = Face::of(bold);
            for c in ascii.chars() {
                let parts: Vec<_> = Lay::parts(face, &c.to_string(), 2.0, true).map(|(_, _, w)| w).collect();
                assert_eq!(parts, [2.0 * MONOSPACE_ADVANCE_EM], "{c}");
            }
            let (mut t, _) = text("Wi 中Ωx\u{301}\u{1F600}", "middle", "baseline", false);
            t.bold = bold;
            t.font = "Lucida Console, MonoSpace".into();
            let bbox = lay_out(&mut t, 14.0);
            let mapped = (4.0 * MONOSPACE_ADVANCE_EM + face.width("中Ω\u{301}")) * 2.0;
            close(&[t.runs[0].width, t.runs[1].width, bbox[2] - bbox[0]], &[mapped, 2.0, mapped + 2.0]);
            assert!(!t.runs[0].fallback);
            assert!(t.runs[1].fallback);
            close(&[t.runs[0].at.0], &[10.0 - (mapped + 2.0) / 2.0]);
        }
    }

    #[test]
    fn monospace_widths_also_place_scripts_fractions_and_bars() {
        let (mut t, _) = text("\\textbf{Wi}_{i}\\frac{WW}{i}", "start", "baseline", false);
        t.font = "monospace".into();
        lay_out(&mut t, 14.0);
        let advance = MONOSPACE_ADVANCE_EM;
        let fraction_at = 10.0 + 4.0 * advance + 1.4 * advance;
        let fraction_width = 3.2 * advance + 0.3;
        close(
            &t.runs.iter().map(|r| r.width).collect::<Vec<_>>(),
            &[4.0 * advance, 1.4 * advance, 3.2 * advance, 1.6 * advance],
        );
        close(
            &[t.runs[2].at.0, t.runs[3].at.0, t.bars[0].a.0, t.bars[0].b.0],
            &[
                fraction_at + 0.15,
                fraction_at + (fraction_width - 1.6 * advance) / 2.0,
                fraction_at + 0.12,
                fraction_at + fraction_width - 0.12,
            ],
        );
    }

    #[test]
    fn default_and_generic_fonts_keep_identical_layout() {
        let (expected, bbox) = text("Wi 中Ω\\textbf{i}_{2}\\frac{ab}{c}\u{1F600}", "end", "middle", true);
        for font in ["", "sans-serif", "serif"] {
            let mut t = TextPrim { font: font.into(), ..expected.clone() };
            assert_eq!(lay_out(&mut t, 14.0), bbox);
            assert_eq!(t.runs, expected.runs);
            assert_eq!(t.bars, expected.bars);
        }
    }

    #[test]
    fn runs_follow_each_other_and_lines_are_a_line_height_apart() {
        let r = Face::REGULAR;
        let (t, bbox) = text("ab\\\\c", "start", "baseline", false);
        assert_eq!(t.runs.len(), 2);
        assert_eq!((t.runs[0].text.as_str(), t.runs[0].at, t.runs[0].size), ("ab", (10.0, 20.0), 2.0));
        close(&[t.runs[0].width, t.runs[1].at.0, t.runs[1].at.1], &[r.width("ab") * 2.0, 10.0, 20.0 - 2.896]);
        close(&bbox, &[10.0, 20.0 - 2.896 - 0.576, 10.0 + r.width("ab") * 2.0, 20.0 + 2.32]);
        // sub- and superscripts at 0.7 of the size of the level next to them, raised 0.35 of it or
        // lowered 0.15
        let (t, _) = text("V_{DD}x^{2^{n}}", "start", "baseline", false);
        let sizes: Vec<f64> = t.runs.iter().flat_map(|r| [r.size, r.at.1 - 20.0]).collect();
        close(&sizes, &[2.0, 0.0, 1.4, -0.3, 2.0, 0.0, 1.4, 0.7, 0.98, 0.7 + 0.49]);
        let v = r.width("V") * 2.0;
        close(&[t.runs[1].at.0, t.runs[2].at.0], &[10.0 + v, 10.0 + v + r.width("DD") * 1.4]);
    }

    #[test]
    fn the_anchor_is_where_the_alignments_say() {
        let w = Face::REGULAR.width("ab") * 2.0;
        for (halign, x) in [("start", 10.0), ("middle", 10.0 - w / 2.0), ("end", 10.0 - w)] {
            let (t, _) = text("ab", halign, "baseline", false);
            close(&[t.runs[0].at.0], &[x]);
        }
        // two lines, from the first one's ascender to the last one's descender
        let h = 2.896;
        for (valign, first) in [
            ("baseline", 20.0),
            ("top", 20.0 - 2.32),
            ("bottom", 20.0 + 0.576 + h),
            ("middle", 20.0 + (h - 2.32 + 0.576) / 2.0),
        ] {
            let (t, bbox) = text("a\\\\b", "start", valign, false);
            close(&[t.runs[0].at.1, t.runs[1].at.1], &[first, first - h]);
            close(&[bbox[1], bbox[3]], &[first - h - 0.576, first + 2.32]);
        }
        // a vertical text reads up from the anchor, the tops of its glyphs to the left
        let (t, bbox) = text("ab", "start", "baseline", true);
        assert_eq!(t.runs[0].at, (10.0, 20.0));
        close(&bbox, &[10.0 - 2.32, 20.0, 10.0 + 0.576, 20.0 + w]);
    }

    #[test]
    fn fractions_bold_italic_and_overlines() {
        let r = Face::REGULAR;
        // the bar at the middle of the em box; the numerator's em box 0.1 of the size above its
        // middle, and the denominator's as far below it
        let (t, _) = text("x\\frac{ab}{c}", "start", "baseline", false);
        let x = 10.0 + r.width("x") * 2.0;
        let (wn, wd) = (r.width("ab") * 1.6, r.width("c") * 1.6);
        let w = wn + 0.3;
        let at: Vec<f64> = t.runs[1..].iter().flat_map(|r| [r.at.0, r.at.1, r.size]).collect();
        let (num, den) = (20.76 + 0.2 + 0.12 * 1.6, 20.76 - 0.2 - 0.88 * 1.6);
        close(&at, &[x + (w - wn) / 2.0, num, 1.6, x + (w - wd) / 2.0, den, 1.6]);
        let bar = &t.bars[0];
        close(&[bar.a.0, bar.a.1, bar.b.0, bar.b.1, bar.stroke.width], &[x + 0.12, 20.76, x + w - 0.12, 20.76, 0.12]);
        let plain =
            (bar.stroke.pixels, bar.stroke.dashes.is_empty(), bar.stroke.cap.as_str(), bar.stroke.join.as_str());
        assert_eq!((bar.stroke.color.as_str(), plain), ("#102030", (false, true, "butt", "miter")));
        // a bar at least 0.8 pixels wide
        let mut small = TextPrim { size: 0.5, ..t.clone() };
        lay_out(&mut small, 14.0);
        assert_eq!(small.bars[0].stroke.width, 0.8 / 14.0);
        // bold in the bold face, italic leaning with the upright advances, an overline 0.06 of the
        // size above the top of the em box
        let (t, bbox) = text("\\textbf{ab}\\textit{\\overline{ab}}", "start", "baseline", false);
        let (b, i) = (Face::BOLD.width("ab") * 2.0, r.width("ab") * 2.0);
        let flags: Vec<(bool, bool)> = t.runs.iter().map(|r| (r.bold, r.italic)).collect();
        assert_eq!(flags, [(true, false), (false, true)]);
        close(&[t.runs[0].width, t.runs[1].width], &[b, i]);
        close(&[t.bars[0].a.0, t.bars[0].a.1, t.bars[0].b.0, t.bars[0].b.1], &[10.0 + b, 21.88, 10.0 + b + i, 21.88]);
        close(&[bbox[0], bbox[2]], &[10.0, 10.0 + b + i + 0.25 * 2.32]);
    }

    #[test]
    fn nested_fractions_and_roots_are_measured_once_each() {
        // looks for a measure as a formula of fractions and roots nested `d` deep is laid out
        let looks = |d: usize| {
            let mut s = String::from("x");
            for i in 0..d {
                s = if i % 3 == 2 { format!("\\sqrt{{{s}}}") } else { format!("\\frac{{{s}}}{{y_{{{i}}}}}") };
            }
            let (mut t, _) = text("", "start", "baseline", false);
            t.lines = rnl_runtime::markup::parse_with_name_formats(&format!("\\({s}\\)"), true);
            MEASURED.with(|m| m.set(0));
            lay_out(&mut t, 14.0);
            assert_eq!((t.runs[0].text.as_str(), t.bars.len()), ("x", d + 3 * (d / 3)));
            MEASURED.with(|m| m.get())
        };
        // a few for each part nested: twice as deep, twice as many (247 and 497; measured again by
        // each fraction and root around them, 9210 and 66720)
        let (a, b) = (looks(30), looks(60));
        assert!(b <= 2 * a + 20 && a <= 20 * 30, "{a} {b}");
    }

    #[test]
    fn runs_the_fonts_do_not_map_are_laid_out_with_the_others() {
        let r = Face::REGULAR;
        // a run for each part, each from where the one before ends, in the faces of the markup: a
        // bold run of hangul as wide as a regular one, and one overline over an italic run of a
        // letter with a mark the fonts do not map and a letter they do
        let (t, bbox) = text("V\\textbf{\u{D55C}\u{AE00}}\\textit{\\overline{x\u{302}y}}", "start", "baseline", false);
        let runs: Vec<(&str, bool, bool, bool)> =
            t.runs.iter().map(|r| (r.text.as_str(), r.bold, r.italic, r.fallback)).collect();
        let want = [
            ("V", false, false, false),
            ("\u{D55C}\u{AE00}", true, false, true),
            ("x\u{302}", false, true, true),
            ("y", false, true, false),
        ];
        assert_eq!(runs, want);
        let widths = [r.width("V") * 2.0, 4.0, 1.1, r.width("y") * 2.0];
        close(&t.runs.iter().map(|r| r.width).collect::<Vec<_>>(), &widths);
        let starts: Vec<f64> = widths.iter().scan(10.0, |u, w| Some(std::mem::replace(u, *u + w))).collect();
        close(&t.runs.iter().map(|r| r.at.0).collect::<Vec<_>>(), &starts);
        let end = starts[3] + widths[3];
        close(&[t.bars[0].a.0, t.bars[0].b.0], &[starts[2], end]);
        close(&bbox, &[10.0, 20.0 - 0.576, end + 0.25 * 2.32, 20.0 + 2.32]);
        // aligned by the estimates, and turned with the text
        let (t, _) = text("\u{D55C}", "middle", "baseline", true);
        assert!(t.runs[0].fallback);
        close(&[t.runs[0].at.0, t.runs[0].at.1, t.runs[0].width], &[10.0, 19.0, 2.0]);
    }

    #[test]
    fn the_parts_of_a_fraction_keep_clear_of_its_bar() {
        // how far below and above its baseline a run's em box reaches
        let em = |r: &TextRun| (r.at.1 - 0.12 * r.size, r.at.1 + 0.88 * r.size);
        // ideographs, which fill the em box, in the regular and the bold face
        for lines in ["\\frac{中}{文字}", "\\textbf{\\frac{国}{量}}"] {
            let (t, _) = text(lines, "start", "baseline", false);
            let bar = t.bars[0].a.1;
            close(&[em(&t.runs[0]).0 - bar, bar - em(&t.runs[1]).1], &[0.2, 0.2]);
        }
        // a subscript in the numerator, and a superscript and an overline in the denominator, reach
        // further: the fraction makes room for them
        let (t, _) = text("\\frac{a_{i}}{\\overline{b}^{2}}", "start", "baseline", false);
        let (bar, over) = (&t.bars[0], &t.bars[1]);
        let low = t.runs[..2].iter().map(|r| em(r).0).fold(f64::MAX, f64::min);
        let high = t.runs[2..].iter().map(|r| em(r).1).fold(over.a.1 + over.stroke.width / 2.0, f64::max);
        close(&[low - bar.a.1, bar.a.1 - high], &[0.2, 0.2]);
        assert!(low < em(&t.runs[0]).0 && high > em(&t.runs[2]).1, "{t:?}");
        // a fraction in a fraction's denominator
        let (t, _) = text("\\frac{a}{\\frac{b}{c}}", "start", "baseline", false);
        let (outer, inner) = (t.bars[0].a.1, t.bars[1].a.1);
        close(&[outer - em(&t.runs[1]).1, inner - em(&t.runs[2]).1], &[0.2, 0.2 * 0.8]);
    }
    #[test]
    fn nested_radicals_have_continuous_bars_and_bounds_in_both_directions() {
        for vertical in [false, true] {
            let (mut t, _) = text("", "start", "baseline", vertical);
            t.lines = rnl_runtime::markup::parse_with_name_formats(r"\(\sqrt{\frac{x^2}{y_1}}\)", true);
            let bbox = lay_out(&mut t, 16.0);
            assert_eq!(t.bars.len(), 5);
            let radical = &t.bars[1..];
            for pair in radical.windows(2) {
                assert_eq!(pair[0].b, pair[1].a);
            }
            for bar in &t.bars {
                for p in [bar.a, bar.b] {
                    assert!(p.0 >= bbox[0] && p.0 <= bbox[2] && p.1 >= bbox[1] && p.1 <= bbox[3], "{bbox:?} {p:?}");
                }
            }
            assert!(bbox[2] > bbox[0] && bbox[3] > bbox[1]);
        }
    }
}
