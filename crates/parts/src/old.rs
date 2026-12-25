//! Symbol libraries of KiCad 4 and 5, which many part sites still give: `.lib`, with descriptions
//! in a `.dcm`. Lengths in them are in thousandths of an inch and angles in tenths of a degree.

use crate::store::{quote, set_field};
use ecad_sexpr::Doc;
use ecad_sexpr::markup::modern_overbars;
use std::collections::BTreeMap;
use std::fmt::Write;

/// What a `.dcm` says about a symbol.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct Texts {
    description: String,
    keywords: String,
    datasheet: String,
}

impl Texts {
    pub fn fill(&self, symbol: &mut Doc) {
        let all = [
            ("Datasheet", &self.datasheet),
            ("Description", &self.description),
            ("ki_keywords", &self.keywords),
        ];
        for (field, text) in all.into_iter().filter(|(_, t)| !t.is_empty()) {
            set_field(symbol, field, text);
        }
    }
}

pub(crate) fn texts(file: &str) -> BTreeMap<String, Texts> {
    let mut out = BTreeMap::new();
    let mut now: Option<(String, Texts)> = None;
    for line in file.lines() {
        let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
        let rest = rest.trim().to_owned();
        match (word, &mut now) {
            ("$CMP", _) => now = Some((rest, Texts::default())),
            ("$ENDCMP", _) => out.extend(now.take()),
            ("D", Some((_, t))) => t.description = rest,
            ("K", Some((_, t))) => t.keywords = rest,
            ("F", Some((_, t))) => t.datasheet = rest,
            _ => {}
        }
    }
    out
}

/// All symbols in an old library by their names, each as a library in the present format.
pub(crate) fn symbols(file: &str) -> Vec<(String, Result<Doc, String>)> {
    let mut out = Vec::new();
    let mut lines = file.lines();
    while let Some(line) = lines.next() {
        if !line.starts_with("DEF ") {
            continue;
        }
        let mut body = vec![line];
        body.extend(lines.by_ref().take_while(|l| l.trim() != "ENDDEF"));
        let words = words(line);
        // Its value is not shown.
        let name = words.get(1).map_or("", |n| n.trim_start_matches('~')).to_owned();
        let aliases = body.iter().filter_map(|l| l.strip_prefix("ALIAS "));
        let aliases = aliases.flat_map(str::split_whitespace).map(str::to_owned);
        for own in std::iter::once(name.clone()).chain(aliases) {
            let text = symbol(&body, &name, &own);
            let doc = text.and_then(|t| Doc::parse(t).map_err(|e| e.to_string()));
            out.push((own, doc));
        }
    }
    out
}

/// Words, of which those in quotes can have spaces.
fn words(line: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let (mut inside, mut open) = (false, false);
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' if inside => out.last_mut().expect("a word is open").extend(chars.next()),
            '"' => {
                if !open {
                    out.push(String::new());
                }
                (inside, open) = (!inside, true);
            }
            c if c.is_whitespace() && !inside => open = false,
            c => {
                if !open {
                    out.push(String::new());
                    open = true;
                }
                out.last_mut().expect("a word is open").push(c);
            }
        }
    }
    out
}

struct Line(Vec<String>);

impl Line {
    fn word(&self, i: usize) -> &str {
        self.0.get(i).map_or("", String::as_str)
    }

    fn number(&self, i: usize) -> Result<f64, String> {
        let bad = || format!("'{}' is not a number", self.0.join(" "));
        self.word(i).parse().ok().filter(|n: &f64| n.is_finite()).ok_or_else(bad)
    }

    /// In millimetres, as text.
    fn mm(&self, i: usize) -> Result<String, String> {
        Ok(mm(self.number(i)?))
    }
}

fn mm(mils: f64) -> String {
    let v = (mils * 0.0254 * 1e6).round() / 1e6;
    format!("{}", if v == 0.0 { 0.0 } else { v })
}

fn symbol(body: &[&str], base: &str, name: &str) -> Result<String, String> {
    let def = Line(words(body[0]));
    let own = quote_name(name);
    let mut out = String::from("(kicad_symbol_lib (version 20241209) (generator \"ecad\")");
    let _ = write!(out, "(symbol {}", quote(&own));
    if def.word(9) == "P" {
        out.push_str("(power)");
    }
    if def.word(5) == "N" {
        out.push_str("(pin_numbers (hide yes))");
    }
    let hidden = if def.word(6) == "N" { "(hide yes)" } else { "" };
    let _ = write!(out, "(pin_names (offset {}){hidden})", def.mm(4)?);
    out.push_str("(exclude_from_sim no) (in_bom yes) (on_board yes)");
    let units = def.number(7).unwrap_or(1.0).max(1.0) as u32;
    let mut parts: BTreeMap<(u32, u32), String> = BTreeMap::new();
    let mut filters: Vec<&str> = Vec::new();
    let (mut in_filters, mut in_drawing) = (false, false);
    let mut fields = String::new();
    for text in &body[1..] {
        let text = text.trim();
        match text {
            "$FPLIST" => in_filters = true,
            "$ENDFPLIST" => in_filters = false,
            "DRAW" => in_drawing = true,
            "ENDDRAW" => in_drawing = false,
            _ if in_filters => filters.push(text),
            _ if text.is_empty() || text.starts_with('#') => {}
            _ if in_drawing => {
                let line = Line(words(text));
                if let Some((unit, style, item)) = item(&line)? {
                    parts.entry((unit, style)).or_default().push_str(&item);
                }
            }
            _ => {
                let line = Line(words(text));
                let number = line.word(0).strip_prefix('F').and_then(|n| n.parse::<u32>().ok());
                if let Some(n) = number {
                    fields += &field(&line, n, base, name)?;
                }
            }
        }
    }
    out.push_str(&fields);
    // Filled in when the file with the texts comes.
    out.push_str(
        "(property \"Description\" \"\" (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))",
    );
    if !filters.is_empty() {
        let _ = write!(
            out,
            "(property \"ki_fp_filters\" {} (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))",
            quote(&filters.join(" "))
        );
    }
    // Its units are different from each other.
    if def.word(8) == "L" {
        out.push_str("(property \"ki_locked\" \"\" (at 0 0 0) (effects (font (size 1.27 1.27))))");
    }
    // Units without anything that is only theirs are units too.
    for unit in 1..=units {
        parts.entry((unit, 1)).or_default();
    }
    for ((unit, style), items) in parts {
        let _ = write!(out, "(symbol {} {items})", quote(&format!("{own}_{unit}_{style}")));
    }
    out.push_str("))");
    Ok(out)
}

/// The signs that names of symbols cannot have.
fn quote_name(name: &str) -> String {
    name.replace('/', "{slash}").replace(':', "{colon}")
}

fn field(line: &Line, number: u32, base: &str, name: &str) -> Result<String, String> {
    let own = match number {
        0 => "Reference",
        1 => "Value",
        2 => "Footprint",
        3 => "Datasheet",
        _ => line.word(9),
    };
    let default = format!("Field{number}");
    let own = if own.is_empty() { &default } else { own };
    let mut value = line.word(1);
    if value == "~" {
        value = "";
    }
    // Another name for the same symbol.
    if number == 1 && (value == base || value.is_empty()) {
        value = name;
    }
    let angle = if line.word(5) == "V" { 90 } else { 0 };
    let hidden = if line.word(6) == "I" { "(hide yes)" } else { "" };
    let (h, v) = (line.word(7), line.word(8).chars().collect::<Vec<_>>());
    let bold_italic = style(v.get(1) == Some(&'I'), v.get(2) == Some(&'B'));
    let up = v.first().map_or("C".to_owned(), char::to_string);
    let (x, y, size) = (line.mm(2)?, line.mm(3)?, line.mm(4)?);
    Ok(format!(
        "(property {} {} (at {x} {y} {angle}) (effects (font (size {size} {size}){bold_italic}){}{hidden}))",
        quote(own),
        quote(&modern_overbars(value)),
        justify(h, &up)
    ))
}

fn style(italic: bool, bold: bool) -> &'static str {
    match (bold, italic) {
        (true, true) => " (bold yes) (italic yes)",
        (true, false) => " (bold yes)",
        (false, true) => " (italic yes)",
        (false, false) => "",
    }
}

fn justify(across: &str, up: &str) -> String {
    let across = match across {
        "L" => " left",
        "R" => " right",
        _ => "",
    };
    let up = match up {
        "T" => " top",
        "B" => " bottom",
        _ => "",
    };
    if across.is_empty() && up.is_empty() {
        String::new()
    } else {
        format!("(justify{across}{up})")
    }
}

/// The unit, the body style, and the item. `None` for what we do not know.
fn item(line: &Line) -> Result<Option<(u32, u32, String)>, String> {
    let part = |unit: usize, style: usize| -> Result<(u32, u32), String> {
        Ok((line.number(unit)?.max(0.0) as u32, line.number(style)?.max(0.0) as u32))
    };
    let look = |width: usize, fill: usize| -> Result<String, String> {
        // 0 is the usual width, and less than that means no line.
        let width = line.number(width)?;
        let fill = match line.word(fill) {
            "F" => "outline",
            "f" => "background",
            _ => "none",
        };
        Ok(format!("(stroke (width {}) (type solid)) (fill (type {fill}))", mm(width)))
    };
    let points = |from: usize, count: usize| -> Result<String, String> {
        let mut out = String::from("(pts");
        for i in 0..count {
            let _ = write!(out, " (xy {} {})", line.mm(from + 2 * i)?, line.mm(from + 2 * i + 1)?);
        }
        Ok(out + ")")
    };
    Ok(Some(match line.word(0) {
        "A" => {
            let (unit, style) = part(6, 7)?;
            let (x, y, r) = (line.number(1)?, line.number(2)?, line.number(3)?);
            let (from, to) = (line.number(4)?, line.number(5)?);
            let at = |tenths: f64| {
                let a = (tenths / 10.0).to_radians();
                (x + r * a.cos(), y + r * a.sin())
            };
            // Drawn the short way round.
            let mut sweep = (to - from).rem_euclid(3600.0);
            if sweep > 1800.0 {
                sweep -= 3600.0;
            }
            // Files with the ends give them more exactly than the angles do.
            let end = |i: usize, usual: (f64, f64)| match (line.number(i), line.number(i + 1)) {
                (Ok(x), Ok(y)) => (x, y),
                _ => usual,
            };
            let (a, m, b) = (end(10, at(from)), at(from + sweep / 2.0), end(12, at(to)));
            let xy = |p: (f64, f64)| format!("{} {}", mm(p.0), mm(p.1));
            let look = look(8, 9)?;
            let arc = format!("(arc (start {}) (mid {}) (end {}) {look})", xy(a), xy(m), xy(b));
            (unit, style, arc)
        }
        "C" => {
            let (unit, style) = part(4, 5)?;
            let (x, y, r) = (line.mm(1)?, line.mm(2)?, line.mm(3)?);
            (unit, style, format!("(circle (center {x} {y}) (radius {r}) {})", look(6, 7)?))
        }
        "S" => {
            let (unit, style) = part(5, 6)?;
            let (a, b, c, d) = (line.mm(1)?, line.mm(2)?, line.mm(3)?, line.mm(4)?);
            let look = look(7, 8)?;
            (unit, style, format!("(rectangle (start {a} {b}) (end {c} {d}) {look})"))
        }
        head @ ("P" | "B") => {
            let count = line.number(1)?.clamp(0.0, 100_000.0) as usize;
            let (unit, style) = part(2, 3)?;
            let head = if head == "P" { "polyline" } else { "bezier" };
            let look = look(4, 5 + 2 * count)?;
            (unit, style, format!("({head} {} {look})", points(5, count)?))
        }
        "T" => {
            let (unit, style) = part(6, 7)?;
            let (angle, x, y, size) = (line.number(1)?, line.mm(2)?, line.mm(3)?, line.mm(4)?);
            // Without quotes `~` stands for a space.
            let text = line.word(8);
            let text = if text.contains(' ') { text.to_owned() } else { text.replace('~', " ") };
            let look = self::style(line.word(9) == "Italic", line.word(10) == "1");
            let hidden = if line.word(5) == "1" { "(hide yes)" } else { "" };
            let item = format!(
                "(text {} (at {x} {y} {angle}) (effects (font (size {size} {size}){look}){}{hidden}))",
                quote(&text),
                justify(line.word(11), line.word(12))
            );
            (unit, style, item)
        }
        "X" => {
            let (unit, style) = part(9, 10)?;
            (unit, style, pin(line)?)
        }
        _ => return Ok(None),
    }))
}

fn pin(line: &Line) -> Result<String, String> {
    let angle = match line.word(6) {
        "U" => 90,
        "L" => 180,
        "D" => 270,
        _ => 0,
    };
    let kind = match line.word(11) {
        "I" => "input",
        "O" => "output",
        "B" => "bidirectional",
        "T" => "tri_state",
        "P" => "passive",
        "W" => "power_in",
        "w" => "power_out",
        "C" => "open_collector",
        "E" => "open_emitter",
        "N" => "no_connect",
        _ => "unspecified",
    };
    let shape = line.word(12);
    let look = match shape.trim_start_matches('N') {
        "I" => "inverted",
        "C" => "clock",
        "IC" | "CI" => "inverted_clock",
        "L" => "input_low",
        "CL" | "LC" => "clock_low",
        "V" => "output_low",
        "F" => "edge_clock_high",
        "X" => "non_logic",
        _ => "line",
    };
    let hidden = if shape.starts_with('N') { "(hide yes)" } else { "" };
    let (x, y, length) = (line.mm(3)?, line.mm(4)?, line.mm(5)?);
    let (number_size, name_size) = (line.mm(7)?, line.mm(8)?);
    let text = |t: &str| quote(&modern_overbars(if t == "~" { "" } else { t }));
    Ok(format!(
        "(pin {kind} {look} (at {x} {y} {angle}) (length {length}) {hidden} \
         (name {} (effects (font (size {name_size} {name_size})))) \
         (number {} (effects (font (size {number_size} {number_size})))))",
        text(line.word(1)),
        text(line.word(2)),
    ))
}
