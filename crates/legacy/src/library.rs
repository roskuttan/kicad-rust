//! Symbol libraries: `.lib` files, with descriptions in `.dcm` files beside them.

use crate::Error;
use crate::lines::{Line, Lines};
use crate::write::{Field, Look, MIL, mm, quote};
use ecad_sexpr::markup::{modern_overbars, unescape};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

/// The version of KiCad 9, which every later one reads.
const HEAD: &str =
    "(kicad_symbol_lib (version 20241209) (generator \"ecad\") (generator_version \"9.0\")\n";

/// A symbol library that was read.
#[derive(Debug, Default)]
pub struct Library {
    pub symbols: Vec<Symbol>,
}

/// A symbol with all that it says, ready to be written under any name.
#[derive(Debug, Clone)]
pub struct Symbol {
    pub name: String,
    /// Other names that only have a value and a description of their own.
    pub aliases: Vec<String>,
    head: String,
    fields: Vec<Field>,
    locked: bool,
    is_power: bool,
    /// The name of the first pin, if it is a hidden power input.
    supply: Option<String>,
    filters: Vec<String>,
    /// The parts of the drawing by unit and body style.
    drawing: BTreeMap<(i32, i32), Vec<String>>,
    /// By name, also for the aliases.
    notes: HashMap<String, Notes>,
}

#[derive(Debug, Clone, Default)]
struct Notes {
    description: String,
    keywords: String,
    datasheet: Option<String>,
}

const NAMES: [&str; 4] = ["Reference", "Value", "Footprint", "Datasheet"];

impl Library {
    /// Reads the text of a `.lib` file, and that of the `.dcm` file if there is one.
    pub fn parse(text: &str, notes: Option<&str>) -> Result<Library, Error> {
        let mut lines = Lines::new(text.trim_start_matches('\u{feff}'));
        let mut first = lines.need()?;
        if !(first.takes("EESchema-LIBRARY") || first.takes("EESchema-LIB"))
            || !first.takes("Version")
        {
            return Err(first.error("this is no symbol library of KiCad"));
        }
        // The oldest have the date in this place.
        let word = first.need()?;
        let version = match word.split_once('.') {
            Some((a, b)) => (a.parse().unwrap_or(2), b.parse().unwrap_or(3)),
            None => (2, 3),
        };
        let mut library = Library::default();
        while let Some(line) = lines.next() {
            if line.peek().eq_ignore_ascii_case("DEF") {
                let symbol = read_symbol(line, &mut lines, version)?;
                // The last one counts if a name is there twice.
                library.symbols.retain(|s| s.name != symbol.name);
                library.symbols.push(symbol);
            }
        }
        if let Some(notes) = notes.filter(|_| version < (3, 0)) {
            library.read_notes(notes);
        }
        Ok(library)
    }

    fn read_notes(&mut self, text: &str) {
        let mut name = String::new();
        let mut all: HashMap<String, Notes> = HashMap::new();
        for line in text.lines() {
            let (key, rest) = line.split_once(' ').unwrap_or((line, ""));
            let rest = rest.trim_end();
            match key.trim_end() {
                "$CMP" => name = rest.trim().to_owned(),
                "D" => all.entry(name.clone()).or_default().description = rest.to_owned(),
                "K" => all.entry(name.clone()).or_default().keywords = rest.to_owned(),
                "F" => all.entry(name.clone()).or_default().datasheet = Some(rest.to_owned()),
                _ => {}
            }
        }
        for s in &mut self.symbols {
            for name in s.aliases.iter().chain([&s.name]) {
                if let Some(notes) = all.remove(name) {
                    s.notes.insert(name.clone(), notes);
                }
            }
        }
    }

    /// The symbol with this name or alias.
    pub fn find(&self, name: &str) -> Option<&Symbol> {
        let named = |s: &&Symbol| s.name == name || s.aliases.iter().any(|a| a == name);
        self.symbols.iter().find(named)
    }

    /// As a `.kicad_sym` file.
    pub fn write(&self) -> String {
        let mut out = HEAD.to_owned();
        for s in &self.symbols {
            out.push_str(&s.write(&s.name, &s.name));
            let own = escape_name(&s.name);
            for alias in &s.aliases {
                let name = quote(&escape_name(alias));
                writeln!(out, "(symbol {name} (extends {})", quote(&own)).unwrap();
                s.write_fields(&mut out, alias, true);
                out.push_str(")\n");
            }
        }
        out.push_str(")\n");
        out
    }
}

/// Characters that names of symbols cannot have are written in another way.
pub fn escape_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        match c {
            '{' => out.push_str("{brace}"),
            '/' => out.push_str("{slash}"),
            '\\' => out.push_str("{backslash}"),
            '<' => out.push_str("{lt}"),
            '>' => out.push_str("{gt}"),
            ':' => out.push_str("{colon}"),
            '"' => out.push_str("{dblquote}"),
            '\n' | '\r' => {}
            c => out.push(c),
        }
    }
    out
}

impl Symbol {
    /// Old supply symbols name the net by their hidden pin. Since KiCad 8 the value does that.
    pub fn net(&self) -> Option<&str> {
        self.supply.as_deref().filter(|_| self.is_power)
    }

    /// The whole symbol as part of a file, under the name `title`, with what is known about
    /// `name`, which is its own name or an alias.
    pub fn write(&self, title: &str, name: &str) -> String {
        let title = match title.split_once(':') {
            Some((library, own)) => format!("{library}:{}", escape_name(own)),
            None => escape_name(title),
        };
        let mut out = format!("(symbol {} {}\n", quote(&title), self.head);
        self.write_fields(&mut out, name, false);
        let own = title.split_once(':').map_or(title.as_str(), |(_, own)| own);
        for ((unit, body), items) in &self.drawing {
            writeln!(out, "(symbol {}", quote(&format!("{own}_{unit}_{body}"))).unwrap();
            items.iter().for_each(|i| writeln!(out, "{i}").unwrap());
            out.push_str(")\n");
        }
        out.push_str(")\n");
        out
    }

    fn write_fields(&self, out: &mut String, name: &str, is_alias: bool) {
        let nothing = Notes::default();
        let notes = self.notes.get(name).unwrap_or(&nothing);
        let most = if is_alias { 4 } else { self.fields.len() };
        for f in &self.fields[..most] {
            let mut f = f.clone();
            match (f.name.as_str(), &notes.datasheet) {
                ("Value", _) => f.text = name.to_owned(),
                ("Datasheet", Some(link)) => f.text = link.clone(),
                _ => {}
            }
            writeln!(out, "{}", f.write()).unwrap();
        }
        let mut hidden = |name: &str, text: String| {
            let mut f = Field::new(name);
            (f.text, f.look.hidden) = (text, name != "ki_locked");
            writeln!(out, "{}", f.write()).unwrap();
        };
        hidden("Description", notes.description.clone());
        if self.locked && !is_alias {
            hidden("ki_locked", String::new());
        }
        if !notes.keywords.is_empty() {
            hidden("ki_keywords", notes.keywords.clone());
        }
        if !self.filters.is_empty() && !is_alias {
            hidden("ki_fp_filters", self.filters.join(" "));
        }
    }
}

fn read_symbol(mut line: Line, lines: &mut Lines, version: (u32, u32)) -> Result<Symbol, Error> {
    line.word();
    let name = unescape(line.need()?);
    let prefix = line.need()?;
    line.need()?;
    let offset = line.mils()?;
    let mut yes = || Ok(line.need()? == "Y");
    let (numbers, names) = (yes()?, yes()?);
    let units = line.number()?.clamp(1, 1000);
    let locked = line.need()? == "L" && version > (2, 2);
    let is_power = line.word() == Some("P");

    let (name, value_hidden) = match name.strip_prefix('~') {
        Some(own) if !own.is_empty() => (own.to_owned(), true),
        _ => (name, false),
    };
    let mut head = if is_power { "(power)".to_owned() } else { String::new() };
    head.push_str(if numbers { "" } else { "(pin_numbers (hide yes))" });
    let hide = if names { "" } else { " (hide yes)" };
    // KiCad leaves out what is as usual.
    const USUAL: i32 = 20 * MIL;
    match (offset, names) {
        (USUAL, true) => {}
        (USUAL, false) => head.push_str("(pin_names (hide yes))"),
        _ => write!(head, "(pin_names (offset {}){hide})", mm(offset)).unwrap(),
    }
    head.push_str(" (exclude_from_sim no) (in_bom yes) (on_board yes)");

    let mut fields: Vec<Field> = NAMES.map(Field::new).to_vec();
    fields[0].text = if prefix == "~" { String::new() } else { prefix.to_owned() };
    fields[0].look.hidden = prefix == "~";
    fields[1].look.hidden = value_hidden;
    fields[2].look.hidden = true;
    fields[3].look.hidden = true;
    let mut s = Symbol {
        name,
        aliases: Vec::new(),
        head,
        fields,
        locked,
        is_power,
        supply: None,
        filters: Vec::new(),
        drawing: BTreeMap::new(),
        notes: HashMap::new(),
    };
    loop {
        let mut line = lines.need()?;
        let word = line.peek().to_ascii_uppercase();
        match word.as_str() {
            "ENDDEF" => {
                // Files name every unit, because programs count them there.
                let bodies = s.drawing.keys().map(|(_, body)| *body).max().unwrap_or(1).max(1);
                for unit in 1..=units {
                    for body in 1..=bodies {
                        s.drawing.entry((unit, body)).or_default();
                    }
                }
                return Ok(s);
            }
            "TI" => {}
            "ALIAS" => {
                line.word();
                while let Some(alias) = line.word() {
                    s.aliases.push(unescape(alias));
                }
            }
            "DRAW" => read_drawing(&mut s, lines, version)?,
            "$FPLIST" => loop {
                let mut line = lines.need()?;
                if line.takes("$ENDFPLIST") {
                    break;
                }
                s.filters.extend(line.word().map(str::to_owned));
            },
            _ if word.starts_with('F') => read_field(&mut s, line)?,
            _ => {}
        }
    }
}

/// `F2 "SOT-23" 0 0 50 H I C CNN "Name"`.
fn read_field(s: &mut Symbol, mut line: Line) -> Result<(), Error> {
    let number = Line::new(&line.need()?[1..], line.number).number()? as usize;
    let mut f = Field::new("");
    let text = line.quoted()?;
    f.text = if text == "~" { String::new() } else { modern_overbars(&text) };
    f.at = line.point()?;
    f.look.size = line.mils()?;
    f.turned = line.letter()? == 'V';
    f.look.hidden = line.letter()? == 'I';
    if !line.is_empty() && !line.rest().starts_with('"') {
        f.look.across = Some(line.letter()?);
        read_style(line.need()?, &mut f.look);
    }
    match NAMES.get(number) {
        Some(name) => {
            f.name = (*name).to_owned();
            if number == 1 {
                f.text = s.name.clone();
            }
            s.fields[number] = f;
        }
        None => {
            let name = line.quoted()?;
            let taken = |name: &str| s.fields.iter().any(|f| f.name == name);
            f.name = name.clone();
            let mut n = 0;
            while taken(&f.name) {
                n += 1;
                f.name = format!("{name}_{n}");
            }
            // A field without a name is lost in KiCad as well.
            if !name.is_empty() {
                s.fields.push(f);
            }
        }
    }
    Ok(())
}

/// `CNN`: the place, italic, bold. The oldest only have the first.
pub fn read_style(word: &str, look: &mut Look) {
    let mut all = word.chars();
    look.upright = all.next();
    look.italic = all.next() == Some('I');
    look.bold = all.next() == Some('B');
}

fn read_drawing(s: &mut Symbol, lines: &mut Lines, version: (u32, u32)) -> Result<(), Error> {
    loop {
        let mut line = lines.need()?;
        if line.takes("ENDDRAW") {
            return Ok(());
        }
        let Some(word) = line.word() else { continue };
        let (at, item) = match word {
            "A" => read_arc(&mut line)?,
            "C" => {
                let [x, y] = point(&mut line)?;
                let radius = mm(line.mils()?);
                let (at, pen) = pen(&mut line)?;
                let fill = fill(&mut line)?;
                (at, format!("(circle (center {x} {y}) (radius {radius}) {pen} {fill})"))
            }
            "S" => {
                let ([x, y], [u, v]) = (point(&mut line)?, point(&mut line)?);
                let (at, pen) = pen(&mut line)?;
                let fill = fill(&mut line)?;
                (at, format!("(rectangle (start {x} {y}) (end {u} {v}) {pen} {fill})"))
            }
            "P" | "B" => {
                let count = line.number()?;
                let (at, pen) = pen(&mut line)?;
                let mut points = String::new();
                for _ in 0..count {
                    let [x, y] = point(&mut line)?;
                    write!(points, " (xy {x} {y})").unwrap();
                }
                let name = if word == "P" { "polyline" } else { "bezier" };
                let fill = fill(&mut line)?;
                (at, format!("({name} (pts{points}) {pen} {fill})"))
            }
            "T" => read_text(&mut line, version)?,
            "X" => {
                let (at, item, supply) = read_pin(&mut line)?;
                let is_first = !s.drawing.values().flatten().any(|i| i.starts_with("(pin "));
                if is_first {
                    s.supply = supply;
                }
                (at, item)
            }
            _ if word.starts_with('#') => continue,
            _ => return Err(line.error("unknown part of a symbol")),
        };
        s.drawing.entry(at).or_default().push(item);
    }
}

/// A place in mm.
fn point(line: &mut Line) -> Result<[String; 2], Error> {
    Ok(line.point()?.map(mm))
}

/// Unit, body style and the width of the pen.
fn pen(line: &mut Line) -> Result<((i32, i32), String), Error> {
    let at = (line.number()?, line.number()?);
    let width = mm(line.mils()?);
    Ok((at, format!("(stroke (width {width}) (type solid))")))
}

/// The oldest files leave this out for no fill.
fn fill(line: &mut Line) -> Result<String, Error> {
    let kind = match line.word() {
        Some("F") => "outline",
        Some("f") => "background",
        Some("N") | None => "none",
        _ => return Err(line.error("unknown fill")),
    };
    Ok(format!("(fill (type {kind}))"))
}

fn read_text(line: &mut Line, version: (u32, u32)) -> Result<((i32, i32), String), Error> {
    let angle = line.number()?;
    let [x, y] = point(line)?;
    let mut look = Look::sized(line.mils()?);
    look.hidden = line.number()? != 0;
    let at = (line.number()?, line.number()?);
    let text = match line.rest().starts_with('"') {
        true => modern_overbars(&line.quoted()?),
        // Texts without quotes have this for spaces.
        false => line.need()?.replace('~', " "),
    };
    let text = quote(&text.replace("''", "\""));
    if version > (2, 0) && !line.is_empty() {
        look.italic = line.need()?.eq_ignore_ascii_case("Italic");
        look.bold = line.number()? > 0;
        if !line.is_empty() {
            look.across = Some(line.letter()?);
            look.upright = Some(line.letter()?);
        }
    }
    Ok((at, format!("(text {text} (at {x} {y} {angle}) {})", look.write())))
}

/// Unit and body style, the text, and the name if it is a hidden power input.
type Pin = ((i32, i32), String, Option<String>);

fn read_pin(line: &mut Line) -> Result<Pin, Error> {
    let own_name = modern_overbars(line.need()?);
    let name = quote(&own_name);
    let number = quote(&modern_overbars(line.need()?));
    let [x, y] = point(line)?;
    let length = mm(line.mils()?);
    let angle = match line.need()? {
        "U" => 90,
        "L" => 180,
        "D" => 270,
        _ => 0,
    };
    let number_look = Look::sized(line.mils()?).write();
    let name_look = Look::sized(line.mils()?).write();
    let at = (line.number()?, line.number()?);
    let kind = match line.need()? {
        "I" => "input",
        "O" => "output",
        "B" => "bidirectional",
        "T" => "tri_state",
        "P" => "passive",
        "U" => "unspecified",
        "W" => "power_in",
        "w" => "power_out",
        "C" => "open_collector",
        "E" => "open_emitter",
        "N" => "no_connect",
        _ => return Err(line.error("unknown type of pin")),
    };
    let shape = line.word().unwrap_or("");
    let has = |c| shape.contains(c);
    let hide = if has('N') { " (hide yes)" } else { "" };
    let shape = match (has('I'), has('C'), has('L'), has('V'), has('F'), has('X')) {
        (false, false, false, false, false, false) => "line",
        (true, false, false, false, false, false) => "inverted",
        (false, true, false, false, false, false) => "clock",
        (true, true, false, false, false, false) => "inverted_clock",
        (false, false, true, false, false, false) => "input_low",
        (false, true, true, false, false, false) => "clock_low",
        (false, false, false, true, false, false) => "output_low",
        (false, false, false, false, true, false) => "edge_clock_high",
        (false, false, false, false, false, true) => "non_logic",
        _ => return Err(line.error("unknown shape of a pin")),
    };
    let text = format!(
        "(pin {kind} {shape} (at {x} {y} {angle}) (length {length}){hide} (name {name} {name_look}) \
         (number {number} {number_look}))"
    );
    let is_supply = kind == "power_in" && has('N');
    Ok((at, text, is_supply.then_some(own_name)))
}

/// Arcs have their ends and their angles. The ends count, but which way the arc goes from one to
/// the other depends on the angles, in the way that the first versions of KiCad drew them.
fn read_arc(line: &mut Line) -> Result<((i32, i32), String), Error> {
    // Everything is y down here, as KiCad has it.
    let turned = |[x, y]: [i32; 2]| [x, -y];
    let center = turned(line.point()?);
    let radius = line.mils()? as f64;
    let angles = [line.number()?.rem_euclid(3600), line.number()?.rem_euclid(3600)];
    let (at, pen) = pen(line)?;
    let fill = fill(line)?;
    let (mut start, mut end) = match line.is_empty() {
        true => {
            let place = |angle: i32| {
                let (sin, cos) = (angle as f64).to_radians().div_by_ten();
                let [x, y] = center;
                [x + (radius * cos).round() as i32, y - (radius * sin).round() as i32]
            };
            (place(angles[0]), place(angles[1]))
        }
        false => (turned(line.point()?), turned(line.point()?)),
    };
    if is_swapped(angles) {
        (start, end) = (end, start);
    }
    let middle = middle(center, start, end);
    let xy = |[x, y]: [i32; 2]| format!("{} {}", mm(x), mm(-y));
    let (start, middle, end) = (xy(start), xy(middle), xy(end));
    Ok((at, format!("(arc (start {start}) (mid {middle}) (end {end}) {pen} {fill})")))
}

trait Tenths {
    /// Sine and cosine of an angle that was meant in tenths of a degree.
    fn div_by_ten(self) -> (f64, f64);
}

impl Tenths for f64 {
    fn div_by_ten(self) -> (f64, f64) {
        (self / 10.0).sin_cos()
    }
}

/// Half way from the start to the end, in the direction in which angles grow when y goes down.
fn middle(center: [i32; 2], start: [i32; 2], end: [i32; 2]) -> [i32; 2] {
    let from = |[x, y]: [i32; 2]| ((x - center[0]) as f64, (y - center[1]) as f64);
    let ((x, y), (u, v)) = (from(start), from(end));
    let mut sweep = v.atan2(u) - y.atan2(x);
    if sweep <= 0.0 {
        sweep += std::f64::consts::TAU;
    }
    let (sin, cos) = (sweep / 2.0).sin_cos();
    let (a, b) = (x * cos - y * sin, x * sin + y * cos);
    [center[0] + a.round() as i32, center[1] + b.round() as i32]
}

/// Port of KiCad's `MapAnglesV6`, in tenths of a degree.
fn is_swapped([mut a, mut b]: [i32; 2]) -> bool {
    if b - a >= 1800 {
        a -= 1;
        b += 1;
    }
    let mirrored = |angle: i32| {
        let (sin, cos) = (angle as f64).to_radians().div_by_ten();
        ((-sin).atan2(cos).to_degrees() * 10.0).round() as i32
    };
    let (a, mut b) = (mirrored(a).rem_euclid(3600), mirrored(b).rem_euclid(3600));
    if b < a {
        b += 3600;
    }
    b - a > 1800
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "\u{feff}EESchema-LIBRARY Version 2.4
#encoding utf-8
DEF ~GND #PWR 0 0 Y N 1 L P
F0 \"#PWR\" 0 -250 50 H I C CNN
F1 \"GND\" 0 -150 50 H V C CNN
F2 \"~\" 0 0 50 H I C CNN
F4 \"say \\\"hi\\\"\" 0 0 50 V V L BIB \"Note\"
ALIAS A/B
DRAW
P 2 0 1 10 0 0 0 -50 N
X ~RST~/A 1 0 0 100 D 50 50 1 1 W N
ENDDRAW
ENDDEF
#End Library
";

    #[test]
    fn a_symbol_with_an_alias() {
        let notes = "EESchema-DOCLIB  Version 2.0\n$CMP A/B\nD Ground of B\n$ENDCMP\n";
        let library = Library::parse(TEXT, Some(notes)).unwrap();
        let text = library.write();
        ecad_sexpr::Doc::parse(text.clone()).unwrap();
        for part in [
            "(symbol \"GND\" (power)(pin_names (offset 0) (hide yes))",
            "(property \"Note\" \"say \\\"hi\\\"\" (at 0 0 90)",
            "(bold yes) (italic yes)) (justify left bottom)",
            "(at 0 0 270) (length 2.54) (hide yes) (name \"~{RST}/A\"",
            "(symbol \"A{slash}B\" (extends \"GND\")",
            "(property \"Description\" \"Ground of B\"",
            "(property \"ki_locked\"",
            "(symbol \"GND_1_1\"",
        ] {
            assert!(text.contains(part), "{part} is not in\n{text}");
        }
        assert_eq!(library.find("A/B").unwrap().name, "GND");
    }

    #[test]
    fn broken_files_say_where() {
        let error = Library::parse(&TEXT.replace("10 0 0 0", "10 x 0 0"), None).unwrap_err();
        assert_eq!((error.line, error.what.as_str()), (10, "expected a number"));
        assert!(Library::parse("PCBNEW", None).is_err());
        // Whatever is cut off, this does not panic.
        for i in 3..TEXT.len() {
            let _ = Library::parse(&TEXT[..i], None);
        }
    }
}
