//! The standard form of the statements an op becomes (4.3): the object first, positional
//! parameters before named ones, the shortest numbers, and no parameter that would not change the
//! result.

use crate::ops::{Attach, Literal, Op, PinOp, Point, Run, RunStyle, ShapeOp, TermKey, TextContent, Vertex};

/// A number as written: rounded to a millionth, in the shortest form that reads back the same, as
/// JavaScript's `String(number)` writes it; never `-0`.
pub fn num(v: f64) -> String {
    let r = (v * 1e6).round() / 1e6;
    if r == 0.0 {
        "0".into()
    } else {
        format!("{r}")
    }
}

pub fn point([x, y]: Point) -> String {
    format!("({}, {})", num(x), num(y))
}

/// A string literal (3.7): in double quotes, a quote doubled. A line break would end the comment
/// that carries the record, so it becomes a space.
pub fn quote(s: &str) -> String {
    let body: String = s.chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).collect();
    format!("\"{}\"", body.replace('"', "\"\""))
}

/// What fills a role: an id, a point, or a set role's members in braces, `{#M3 #M9}`, `{}` when
/// it is left empty.
fn given(a: &Attach) -> String {
    match a {
        Attach::Id(id) => id.clone(),
        Attach::At(p) => point(*p),
        Attach::Set(members) => format!("{{{}}}", members.iter().map(given).collect::<Vec<_>>().join(" ")),
    }
}

/// A role in role parentheses: an ASCII name as it is, any other in quotes, which is the name
/// itself and never an alias (3.6, 16.5).
fn role_name(role: &str) -> String {
    let plain = role.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && role.chars().next().is_some_and(|c| !c.is_ascii_digit());
    if plain {
        role.to_string()
    } else {
        quote(role)
    }
}

/// Text markup (13.6) from lines of runs, which reads back as the same runs: each line's runs in
/// turn, lines apart by `\\`.
pub fn markup(lines: &[Vec<Run>]) -> String {
    lines.iter().map(|l| runs(l, RunStyle::default())).collect::<Vec<_>>().join("\\\\")
}

/// Runs inside a group whose style is `outer`: each run says only how it differs from it, as the
/// markup reader adds a group's style to what is inside it.
fn runs(list: &[Run], outer: RunStyle) -> String {
    list.iter()
        .map(|run| {
            let (mut body, style) = match run {
                Run::Text { text, style } => {
                    let body = escape(text);
                    (if style.upright { format!("\\(\\mathrm{{{body}}}\\)") } else { body }, *style)
                }
                Run::Sqrt { radicand, style } => (format!("\\(\\sqrt{{{}}}\\)", math_runs(radicand, *style)), *style),
                Run::Frac { num, den, style } => {
                    (format!("\\frac{{{}}}{{{}}}", runs(num, *style), runs(den, *style)), *style)
                }
            };
            if style.italic && !outer.italic {
                body = format!("\\textit{{{body}}}");
            }
            if style.bold && !outer.bold {
                body = format!("\\textbf{{{body}}}");
            }
            if style.overline && !outer.overline {
                body = format!("\\overline{{{body}}}");
            }
            for _ in outer.level..style.level {
                body = format!("^{{{body}}}");
            }
            for _ in style.level..outer.level {
                body = format!("_{{{body}}}");
            }
            body
        })
        .collect()
}

/// Inside a root, the language's math subset applies; callers validate that this representation
/// reads back without changing any run, including literal attributes that cannot be reconstructed.
fn math_runs(list: &[Run], outer: RunStyle) -> String {
    list.iter()
        .map(|run| {
            let (mut body, style) = match run {
                Run::Text { text, style } => {
                    let text = escape(text);
                    (if style.italic && !style.upright { text } else { format!("\\mathrm{{{text}}}") }, *style)
                }
                Run::Frac { num, den, style } => {
                    (format!("\\frac{{{}}}{{{}}}", math_runs(num, *style), math_runs(den, *style)), *style)
                }
                Run::Sqrt { radicand, style } => (format!("\\sqrt{{{}}}", math_runs(radicand, *style)), *style),
            };
            if style.bold && !outer.bold {
                body = format!("\\textbf{{{body}}}");
            }
            if style.overline && !outer.overline {
                body = format!("\\overline{{{body}}}");
            }
            for _ in outer.level..style.level {
                body = format!("^{{{body}}}");
            }
            for _ in style.level..outer.level {
                body = format!("_{{{body}}}");
            }
            body
        })
        .collect()
}

/// A structured formula must have an exact textual representation. For example, an expanded
/// attribute with spaces needs its original markup; silently dropping its spaces is not an edit.
pub(crate) fn check_math_content(content: &TextContent) -> Result<(), String> {
    fn has_math(runs: &[Run]) -> bool {
        runs.iter().any(|run| match run {
            Run::Text { style, .. } => style.upright,
            Run::Frac { num, den, .. } => has_math(num) || has_math(den),
            Run::Sqrt { .. } => true,
        })
    }
    fn normalize(runs: &[Run]) -> Vec<Run> {
        runs.iter()
            .flat_map(|run| match run {
                Run::Text { text, style } => {
                    text.chars().map(|c| Run::Text { text: c.to_string(), style: *style }).collect()
                }
                Run::Frac { num, den, style } => {
                    vec![Run::Frac { num: normalize(num), den: normalize(den), style: *style }]
                }
                Run::Sqrt { radicand, style } => vec![Run::Sqrt { radicand: normalize(radicand), style: *style }],
            })
            .collect()
    }
    fn from_runtime(runs: &[rnl_runtime::markup::Run]) -> Vec<Run> {
        use rnl_runtime::markup as m;
        let style = |s: &m::RunStyle| RunStyle {
            level: s.level,
            bold: s.bold,
            italic: s.italic,
            upright: s.upright,
            overline: s.overline,
        };
        runs.iter()
            .map(|run| match run {
                m::Run::Text { text, style: s } => Run::Text { text: text.clone(), style: style(s) },
                m::Run::Frac { num, den, style: s } => {
                    Run::Frac { num: from_runtime(num), den: from_runtime(den), style: style(s) }
                }
                m::Run::Sqrt { radicand, style: s } => Run::Sqrt { radicand: from_runtime(radicand), style: style(s) },
            })
            .collect()
    }
    let TextContent::Lines(lines) = content else { return Ok(()) };
    if !lines.iter().any(|line| has_math(line)) {
        return Ok(());
    }
    let text = markup(lines);
    let parsed = rnl_runtime::markup::parse_with_name_formats(&text, true);
    if !rnl_runtime::markup::problems_with_name_formats(&text, true).is_empty()
        || parsed.len() != lines.len()
        || parsed.iter().zip(lines).any(|(actual, wanted)| normalize(&from_runtime(actual)) != normalize(wanted))
    {
        return Err("these formula runs cannot be written without changing their content or style; provide the original markup instead of lines".into());
    }
    Ok(())
}

/// Plain text as markup: the characters the reader takes as markup escaped, a backslash as
/// `\textbackslash{}`, whose braces keep a space after it.
fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\textbackslash{}"),
            '_' | '{' | '}' | '$' | '%' | '&' | '#' | '^' => {
                out.push('\\');
                out.push(c);
            }
            '\0' => {}
            c => out.push(c),
        }
    }
    out
}

fn literal(v: &Literal) -> String {
    match v {
        Literal::Str(s) => quote(s),
        Literal::Num(n) => num(*n),
        Literal::Bool(b) => b.to_string(),
        Literal::List(items) => format!("[{}]", items.iter().map(literal).collect::<Vec<_>>().join(", ")),
    }
}

/// A usage's parameter as the snapshot reads it back: a number exactly, in the shortest form that
/// reads back the same, never `-0`; a list in brackets.
fn parameter(v: &Literal) -> String {
    match v {
        Literal::Num(n) if *n == 0.0 => "0".into(),
        Literal::Num(n) => format!("{n}"),
        Literal::List(items) => format!("[{}]", items.iter().map(parameter).collect::<Vec<_>>().join(", ")),
        _ => literal(v),
    }
}

fn content(text: &TextContent) -> String {
    match text {
        TextContent::Markup(m) => m.clone(),
        TextContent::Lines(lines) => markup(lines),
    }
}

/// A graphic (9.2.5): a rectangle, circle or ellipse given by its centre is written on that point;
/// the others with their points. Its parameters, then its style properties, in the order given.
pub fn shape(s: &ShapeOp) -> String {
    let params: Vec<String> = s.params.iter().chain(&s.style).map(|(k, v)| format!("{k}={}", literal(v))).collect();
    let keyword = format!(
        "@{}{}",
        s.shape.to_uppercase(),
        if params.is_empty() { String::new() } else { format!("({})", params.join(", ")) }
    );
    if s.points.len() == 1 {
        format!("{} {keyword}", point(s.points[0]))
    } else {
        format!("{keyword} {{{}}}", s.points.iter().map(|p| point(*p)).collect::<Vec<_>>().join(" "))
    }
}

/// `@SET-SYMBOL`, with the host terminals its pins bind when the request gives them (9.2.4):
/// `@SET-SYMBOL(terminals=[[1, "d"], [2, "g"]]) $NMOS`.
fn set_symbol(symbol: &str, terminals: &[(TermKey, String)]) -> String {
    if terminals.is_empty() {
        return format!("@SET-SYMBOL {symbol}");
    }
    let pairs: Vec<String> = terminals
        .iter()
        .map(|(host, name)| match host {
            TermKey::Num(n) => format!("[{n}, {}]", quote(name)),
            TermKey::Name(s) => format!("[{}, {}]", quote(s), quote(name)),
        })
        .collect();
    format!("@SET-SYMBOL(terminals=[{}]) {symbol}", pairs.join(", "))
}

/// A pin (9.2.4): `terminal=` a number, a name, or a list of them for a bus pin.
fn pin(p: &PinOp) -> String {
    let key = |t: &TermKey| match t {
        TermKey::Num(n) => n.to_string(),
        TermKey::Name(s) => quote(s),
    };
    let terminal = match p.terminals.as_slice() {
        [one] if !p.bus => key(one),
        many => format!("[{}]", many.iter().map(key).collect::<Vec<_>>().join(", ")),
    };
    let mut params = Vec::new();
    if !p.terminals.is_empty() {
        params.push(format!("terminal={terminal}"));
    }
    params.extend(p.label.iter().map(|l| format!("label={}", quote(&content(l)))));
    params.extend(p.direction.iter().map(|d| format!("direction={}", quote(d))));
    let mut written = format!("{} @PIN({})", point(p.at), params.join(", "));
    for name in &p.names {
        written.push_str(&format!(" => %{}", rnl_runtime::model::quoted(name)));
    }
    written
}

/// The `@TEXT(…)` of an add-text op: what it says and how it is drawn.
fn text_call(op: &Op) -> String {
    let Op::AddText { key, text, offset, halign, valign, rotate, fix_rotate, upright, size, style, .. } = op else {
        unreachable!("a text call is written for an add-text")
    };
    let mut params = vec![quote(&content(text))];
    params.extend(key.iter().map(|k| format!("key={}", quote(k))));
    if let Some([dx, dy]) = offset {
        params.push(format!("dx={}, dy={}", num(*dx), num(*dy)));
    }
    // What a text without a key starts from is the default alignment and no rotation, so a
    // value equal to it is left out. A text with a key is the sub-object `object::key`, which
    // starts from what the symbol of the object writes for that key and which later
    // statements override parameter by parameter (13.3, 8.4): a value left out there is the
    // symbol's, not the default, so it is written as given.
    let keyed = key.is_some();
    params.extend(halign.iter().filter(|h| keyed || *h != "start").map(|h| format!("halign={}", quote(h))));
    params.extend(valign.iter().filter(|v| keyed || *v != "baseline").map(|v| format!("valign={}", quote(v))));
    params.extend(rotate.iter().filter(|r| keyed || **r != 0.0).map(|r| format!("rotate={}", num(*r))));
    params.extend(fix_rotate.iter().map(|fixed| format!("fix_rotate={fixed}")));
    params.extend(upright.iter().map(|value| format!("upright={value}")));
    params.extend(size.iter().map(|s| format!("size={}", num(*s))));
    params.extend(style.iter().map(|(k, v)| format!("{k}={}", literal(v))));
    format!("@TEXT({})", params.join(", "))
}

/// The facts of a position: `@PLACE` and `@ORIENT`. An orientation given is written, R0 too: without
/// an ORIENT the orientation is the solver's to choose (11.2), not R0.
fn placed(at: &Option<Point>, orient: &Option<String>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(p) = at {
        out.push(format!("@PLACE{}", point(*p)));
    }
    if let Some(o) = orient {
        out.push(format!("@ORIENT({})", quote(o)));
    }
    out
}

/// A style (9.3) of the properties given, in their order, with no base style.
pub fn define_style(name: &str, props: &[(String, Literal)]) -> String {
    let props: Vec<String> = props.iter().map(|(k, v)| format!("{}={}", role_name(k), literal(v))).collect();
    format!("{name} = @DEFINE-STYLE({}) {{}}", props.join(", "))
}

/// The statements of a level op, in order (`use-package` writes none: it goes into the header);
/// `style` names the style that the op's `style` is defined as in its level, and `definition` the
/// junction definition the caller resolved in the target level (13.2), which an `add-point` with
/// `junction` attaches: None writes points without dots. A wire on no net is written on the empty
/// node (6.3, 13.1).
pub fn statements_with_junction(op: &Op, style: Option<&str>, definition: Option<&str>) -> Vec<String> {
    match op {
        Op::Set { object, symbol, terminals, at, orient, .. } => {
            let mut facts: Vec<String> = symbol.iter().map(|s| set_symbol(s, terminals)).collect();
            facts.extend(style.map(|s| format!("@SET-STYLE {s}")));
            facts.extend(placed(at, orient));
            vec![format!("{object} {}", facts.join(" => "))]
        }
        Op::AddUsage { name, definition, attach, params, symbol, terminals, at, orient, .. } => {
            // each object with the role it fills, so that the roles are those of the request
            // whatever order it writes them in, and a role the definition lacks fails (9.4); the
            // parameters by name, so that one the definition lacks fails as well
            let roles: Vec<String> =
                attach.iter().map(|(role, a)| format!("{}({})", given(a), role_name(role))).collect();
            let params: Vec<String> =
                params.iter().map(|(k, v)| format!("{}={}", role_name(k), parameter(v))).collect();
            let params = if params.is_empty() { String::new() } else { format!("({})", params.join(", ")) };
            let mut parts = vec![format!("{definition} @ATTACH{params} {}", roles.join(" "))];
            parts.extend(symbol.iter().map(|s| set_symbol(s, terminals)));
            parts.extend(style.map(|s| format!("@SET-STYLE {s}")));
            parts.extend(placed(at, orient));
            parts.extend(name.iter().cloned());
            vec![parts.join(" => ")]
        }
        Op::AddPoint { name, at, junction } => {
            let mut out = vec![format!("{name} = {}", point(*at))];
            if let (true, Some(definition)) = (junction, definition) {
                out.push(format!("{definition} @ATTACH {name}"));
            }
            out
        }
        Op::AddWire { name, nets, via, mode, style } => {
            let mut params: Vec<String> =
                mode.iter().filter(|m| *m != "auto").map(|m| format!("mode={}", quote(m))).collect();
            params.extend(style.iter().map(|(k, v)| format!("{k}={}", literal(v))));
            let params = if params.is_empty() { String::new() } else { format!("({})", params.join(", ")) };
            let vertices: Vec<String> = via
                .iter()
                .map(|v| match v {
                    Vertex::Terminal(t) => t.clone(),
                    Vertex::Pin { reference, .. } => reference.clone(),
                    Vertex::Point(p) => p.clone(),
                    Vertex::Usage { usage, role } => format!("{usage}:{role}"),
                    Vertex::At(p) => point(*p),
                })
                .collect();
            // several nets are one set, which the net slot takes whole: a bus (5.2.1, 13.1)
            let nets = match nets.as_slice() {
                [] => "&".into(),
                [one] => one.clone(),
                _ => format!("{{{}}}", nets.join(" ")),
            };
            let wire = format!("{nets} @WIRE{params} {{{}}}", vertices.join(" "));
            vec![match name {
                Some(n) => format!("{wire} => {n}"),
                None => wire,
            }]
        }
        Op::AddText { name, attach, at, .. } => {
            let text = text_call(op);
            let mut out = match (attach, at) {
                (Some(o), Some(p)) => format!("{o} {text} => @PLACE{}", point(*p)),
                (Some(o), None) => format!("{o} {text}"),
                (None, Some(p)) => format!("{} {text}", point(*p)),
                (None, None) => unreachable!("an add-text without a place is refused when read"),
            };
            if let Some(n) = name {
                out = format!("{out} => {n}");
            }
            vec![out]
        }
        // a rule (10.4): the selection of the kind with its conditions, then the text it draws on each
        // of the objects selected
        Op::AddRule { select, definition, params, action } => {
            let params: Vec<String> = params.iter().map(|(k, v)| format!("{k}={}", literal(v))).collect();
            let params = if params.is_empty() { String::new() } else { format!("({})", params.join(", ")) };
            let of = definition.as_ref().map(|d| format!(" {d}")).unwrap_or_default();
            let does = match action {
                crate::ops::RuleAction::Text(text) => text_call(text),
                crate::ops::RuleAction::SetSymbol(symbol) => format!("@SET-SYMBOL {symbol}"),
            };
            vec![format!("# @SELECT-{}{params}{of} => {does}", select.to_uppercase())]
        }
        // several items are one set, whose members are added or removed (5.2.2)
        Op::Membership { add, items, set } => {
            let what = match items.as_slice() {
                [one] => one.clone(),
                _ => format!("{{{}}}", items.join(" ")),
            };
            vec![format!("{what} @{} {set}", if *add { "ADD-TO" } else { "REMOVE-FROM" })]
        }
        Op::UsePackage { .. } | Op::DeclareDevice { .. } => Vec::new(),
        // the annotation's place, then its parameters: the turn and the mirror when they change the
        // result, the definition's parameters, then the style properties, each in the order given
        Op::AddAnnotation { name, attach, at, source, rotate, mirror, params, style, layer } => {
            let place = match (attach, at) {
                (Some(o), _) => o.clone(),
                (None, Some(p)) => point(*p),
                (None, None) => unreachable!("an add-annotation without a place is refused when read"),
            };
            let mut written: Vec<String> =
                rotate.iter().filter(|r| **r != 0.0).map(|r| format!("rotate={}", num(*r))).collect();
            written.extend(mirror.iter().filter(|m| **m).map(|_| "mirror=true".to_string()));
            written.extend(params.iter().map(|(k, v)| format!("{}={}", role_name(k), parameter(v))));
            written.extend(style.iter().map(|(k, v)| format!("{k}={}", literal(v))));
            let written = if written.is_empty() { String::new() } else { format!("({})", written.join(", ")) };
            let mut parts = vec![format!("{place} @ANNOTATION{written} {source}")];
            parts.extend(layer.iter().map(|l| format!("@LAYER({})", quote(l))));
            parts.extend(name.iter().cloned());
            vec![parts.join(" => ")]
        }
        Op::AddShape { name, shape: s, layer } => {
            let mut parts = vec![shape(s)];
            parts.extend(layer.iter().map(|l| format!("@LAYER({})", quote(l))));
            parts.extend(name.iter().cloned());
            vec![parts.join(" => ")]
        }
        // a statement of several lines: its body one statement a line, indented by two
        Op::DefineSymbol { name, bbox, pins, prims } => {
            let params = bbox.map(|b| format!("(box=[{}])", b.map(num).join(", "))).unwrap_or_default();
            let body: Vec<String> = pins.iter().map(pin).chain(prims.iter().map(shape)).collect();
            let mut lines = vec![format!("{name} = @DEFINE-SYMBOL{params} {{")];
            for (k, s) in body.iter().enumerate() {
                lines.push(format!("  {s}{}", if k + 1 < body.len() { ";" } else { "" }));
            }
            lines.push("}".into());
            vec![lines.join("\n")]
        }
    }
}

/// The USE-PACKAGE of a header record.
pub fn use_package(name: &str, version: Option<&str>, path: Option<&str>) -> String {
    let mut params = vec![format!("name={}", quote(name))];
    params.extend(version.map(|v| format!("version={}", quote(v))));
    params.extend(path.map(|p| format!("path={}", quote(p))));
    format!("@USE-PACKAGE({})", params.join(", "))
}

/// The DEVICE of a header record (6.12): `@DEVICE(name=…, model=…, terminals=[…], type=…)`, with
/// the parameters given, in that order.
pub fn device(
    name: Option<&str>,
    model: Option<&str>,
    terminals: Option<&[String]>,
    device_type: Option<&str>,
) -> String {
    let mut params: Vec<String> = name.iter().map(|n| format!("name={}", quote(n))).collect();
    params.extend(model.map(|m| format!("model={}", quote(m))));
    params.extend(
        terminals.map(|t| format!("terminals=[{}]", t.iter().map(|n| quote(n)).collect::<Vec<_>>().join(", "))),
    );
    params.extend(device_type.map(|t| format!("type={}", quote(t))));
    format!("@DEVICE({})", params.join(", "))
}

/// A statement as lines of at most `width` characters, broken only at spaces outside strings: best
/// outside brackets, else after a comma inside them, such as between the parameters of a long
/// TEXT; the lines after the first are indented by `indent` more. A string value that a line
/// cannot hold is written in pieces, one ending a line and the next starting the one after (2.2,
/// 3.7). A stretch with no such space and no string value to cut, such as a long quoted name,
/// stays longer.
pub fn wrap(statement: &str, width: usize, indent: usize) -> Vec<String> {
    let mut chars: Vec<char> = statement.chars().collect();
    // each round cuts one string value where a line ends, until no line has one to cut; each cut
    // makes a line fit, so the rounds are fewer than the characters
    let mut lines = break_lines(&chars, width, indent);
    for _ in 0..statement.len() {
        let cut = lines.iter().enumerate().find_map(|(k, &(start, end))| {
            let room = if k == 0 { width } else { width.saturating_sub(indent) };
            if end - start > room {
                cut_at(&chars, start + room)
            } else {
                None
            }
        });
        let Some(at) = cut else { break };
        // the piece closes here, and the next opens after a space, where the line breaks
        chars.splice(at..at, ['"', ' ', '"']);
        lines = break_lines(&chars, width, indent);
    }
    let pad = " ".repeat(indent);
    lines
        .into_iter()
        .enumerate()
        .map(|(k, (start, end))| {
            let line: String = chars[start..end].iter().collect();
            if k == 0 {
                line
            } else {
                format!("{pad}{line}")
            }
        })
        .collect()
}

/// The lines of [`wrap`], as the start and the end of each in `chars`.
fn break_lines(chars: &[char], width: usize, indent: usize) -> Vec<(usize, usize)> {
    // the places a line may break: spaces outside strings and outside ( ) and [ ], and second
    // best, spaces after a comma inside them or between two pieces of a string
    let (mut outside, mut inside) = (Vec::new(), Vec::new());
    let (mut in_string, mut depth) = (false, 0i32);
    for (k, &c) in chars.iter().enumerate() {
        match c {
            '"' => in_string = !in_string, // a doubled quote toggles twice
            '(' | '[' if !in_string => depth += 1,
            ')' | ']' if !in_string => depth -= 1,
            ' ' if !in_string && depth == 0 => outside.push(k),
            ' ' if !in_string && k > 0 && chars[k - 1] == ',' => inside.push(k),
            ' ' if !in_string && k > 0 && chars[k - 1] == '"' && chars.get(k + 1) == Some(&'"') => inside.push(k),
            _ => {}
        }
    }
    let mut lines = Vec::new();
    let mut start = 0;
    loop {
        let room = if lines.is_empty() { width } else { width.saturating_sub(indent) };
        if chars.len() - start <= room {
            break;
        }
        // the last break that fits, outside brackets before inside; else the first one after
        let fits = |breaks: &[usize]| breaks.iter().copied().rev().find(|&b| b > start && b - start <= room);
        let after = |breaks: &[usize]| breaks.iter().copied().find(|&b| b > start);
        let Some(at) = fits(&outside).or_else(|| fits(&inside)).or_else(|| after(&outside)).or_else(|| after(&inside))
        else {
            break;
        };
        lines.push((start, at));
        start = at + 1;
    }
    lines.push((start, chars.len()));
    lines
}

/// Where to close a piece of the string value that runs past `limit`, the first character a line
/// does not hold: after its last space that the line holds, else at the limit, never between the
/// two quotes of a `""` and never leaving a piece empty.
fn cut_at(chars: &[char], limit: usize) -> Option<usize> {
    let (open, close) = string_values(chars).into_iter().find(|&(open, close)| open < limit && close >= limit)?;
    // the closing quote of the piece is at the cut, so the piece's text ends before limit - 1
    let last = limit.checked_sub(1)?;
    let spaced = (open + 1..last).rev().find(|&k| chars[k] == ' ').map(|k| k + 1);
    let mut at = spaced.unwrap_or(last);
    // a `""` stays whole: the quotes before the cut pair up
    if chars[open + 1..at].iter().rev().take_while(|&&c| c == '"').count() % 2 == 1 {
        at -= 1;
    }
    (at > open + 1 && at < close).then_some(at)
}

/// The strings of a statement written as a value, each as its opening and its closing quote: in
/// the brackets of a keyword's parameters, or of an array there, after `(`, `,`, `[`, `=` or the
/// piece before, and not before `=`, which a quoted parameter name is (3.7). A quoted name after
/// `#`, `&`, `%`, `$`, `?` or `:` and a role are not values.
fn string_values(chars: &[char]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    // for each open bracket, whether a value is written in it
    let mut brackets: Vec<bool> = Vec::new();
    let mut piece_before = false;
    let mut k = 0;
    while k < chars.len() {
        match chars[k] {
            '(' => {
                let mut i = k;
                while i > 0 && (chars[i - 1].is_alphanumeric() || chars[i - 1] == '_' || chars[i - 1] == '-') {
                    i -= 1;
                }
                brackets.push(i < k && i > 0 && chars[i - 1] == '@');
            }
            '[' => brackets.push(brackets.last() == Some(&true)),
            ')' | ']' => {
                brackets.pop();
            }
            '"' => {
                let open = k;
                k += 1;
                while k < chars.len() && !(chars[k] == '"' && chars.get(k + 1) != Some(&'"')) {
                    k += if chars[k] == '"' { 2 } else { 1 };
                }
                let close = k.min(chars.len().saturating_sub(1));
                let before = chars[..open].iter().rev().find(|c| **c != ' ');
                let next = chars.get(close + 1..).and_then(|rest| rest.iter().find(|c| **c != ' '));
                let value = brackets.last() == Some(&true)
                    && next != Some(&'=')
                    && match before {
                        Some('(' | ',' | '[' | '=') => true,
                        Some('"') => piece_before,
                        _ => false,
                    };
                if value {
                    out.push((open, close));
                }
                piece_before = value;
            }
            _ => {}
        }
        k += 1;
    }
    out
}
