//! One schematic page: a `.sch` file.

use crate::Error;
use crate::library::read_style;
use crate::lines::{Line, Lines};
use crate::write::{Field, Look, MIL, mm, quote};
use ecad_project::Picture;
use ecad_sexpr::markup::modern_overbars;
use std::fmt::Write;

/// What a file says. The parts and the boxes for sheets need the other pages before they can be
/// written, the rest is written already.
#[derive(Debug, Default)]
pub struct Page {
    pub paper: String,
    pub title: String,
    pub aliases: Vec<String>,
    /// Without their ids, for which there is an `@`.
    pub items: Vec<String>,
    pub parts: Vec<Part>,
    pub sheets: Vec<Sheet>,
}

/// A symbol on the page.
#[derive(Debug)]
pub struct Part {
    /// `Library:Name`, or only the name in files before KiCad 5.
    pub symbol: String,
    pub unit: i32,
    pub body: i32,
    /// Empty if the file has none.
    pub id: String,
    pub at: [i32; 2],
    /// The rotation and the mirror as files have them now.
    pub turn: &'static str,
    pub fields: Vec<Field>,
    pub places: Vec<Place>,
}

/// The number of a part on one of the sheets that show the page.
#[derive(Debug)]
pub struct Place {
    /// The ids of the sheets from the first one below the root.
    pub path: Vec<String>,
    pub reference: String,
    pub unit: i32,
}

/// The box that stands for another page.
#[derive(Debug, Default)]
pub struct Sheet {
    pub at: [i32; 2],
    pub size: [i32; 2],
    pub id: String,
    pub name: String,
    pub file: String,
    /// Of the texts for name and file.
    pub sizes: [i32; 2],
    /// Without their ids, as above.
    pub pins: Vec<String>,
    /// All pins are at the top or bottom.
    pub is_upright: bool,
}

/// Old ids are 8 digits. They are the end of a new one.
pub fn long_id(old: &str) -> String {
    let is_old = old.len() == 8 && old.bytes().all(|b| b.is_ascii_hexdigit());
    match is_old {
        true if old == "00000000" => String::new(),
        true => format!("00000000-0000-0000-0000-0000{}", old.to_ascii_lowercase()),
        false if old.len() == 36 => old.to_ascii_lowercase(),
        false => String::new(),
    }
}

impl Page {
    pub fn parse(text: &str) -> Result<Page, Error> {
        let mut lines = Lines::new(text.trim_start_matches('\u{feff}'));
        let mut first = lines.need()?;
        let words = ["EESchema", "Schematic", "File", "Version"];
        if !words.iter().all(|w| first.takes(w)) {
            return Err(first.error("this is no schematic of KiCad"));
        }
        let version = first.number()?;
        while lines.need()?.rest() != "EELAYER END" {}

        let mut page = Page { paper: "(paper \"A4\")".to_owned(), ..Page::default() };
        while let Some(mut line) = lines.next() {
            let Some(word) = line.word() else { continue };
            match word {
                "$Descr" => read_paper(&mut page, line, &mut lines)?,
                "$Comp" => page.parts.push(read_part(&mut lines, version)?),
                "$Sheet" => page.sheets.push(read_sheet(&mut lines)?),
                "$Bitmap" => page.items.extend(read_picture(&mut lines)?),
                "Connection" | "NoConn" => {
                    line.need()?;
                    let [x, y] = line.point()?.map(mm);
                    page.items.push(match word {
                        "NoConn" => format!("(no_connect (at {x} {y}) @)"),
                        _ => format!("(junction (at {x} {y}) (diameter 0) (color 0 0 0 0) @)"),
                    });
                }
                "Wire" => page.items.push(read_wire(line, &mut lines)?),
                "Entry" => page.items.push(read_entry(line, &mut lines)?),
                "Text" => page.items.push(read_text(line, &mut lines, version)?),
                "BusAlias" => {
                    let mut text = format!("(bus_alias {} (members", quote(line.need()?));
                    while let Some(member) = line.word() {
                        write!(text, " {}", quote(member)).unwrap();
                    }
                    page.aliases.push(text + "))");
                }
                // A mark of the electrical checks until 2009.
                "Kmarq" => {}
                "$EndSCHEMATC" => return Ok(page),
                _ => return Err(line.error("unknown item")),
            }
        }
        // The first version has no end.
        if version > 1 { Err(lines.error("the file ends too early")) } else { Ok(page) }
    }
}

fn read_paper(page: &mut Page, mut line: Line, lines: &mut Lines) -> Result<(), Error> {
    let name = line.need()?;
    let size = line.point()?.map(mm);
    page.paper = match name {
        "User" => format!("(paper \"User\" {} {})", size[0], size[1]),
        _ if line.word() == Some("portrait") => format!("(paper {} portrait)", quote(name)),
        _ => format!("(paper {})", quote(name)),
    };
    let mut title = String::new();
    loop {
        let mut line = lines.need()?;
        let word = line.word().unwrap_or("");
        let key = match word {
            "$EndDescr" => break,
            "Title" => "title",
            "Date" => "date",
            "Rev" => "rev",
            "Comp" => "company",
            _ if word.starts_with("Comment") => "comment",
            _ => continue,
        };
        let text = line.quoted()?;
        if text.is_empty() {
            continue;
        }
        let number = word.strip_prefix("Comment").map_or(String::new(), |n| format!("{n} "));
        write!(title, " ({key} {number}{})", quote(&text)).unwrap();
    }
    page.title = if title.is_empty() { title } else { format!("(title_block{title})") };
    Ok(())
}

fn read_wire(mut line: Line, lines: &mut Lines) -> Result<String, Error> {
    let kind = match line.need()? {
        "Wire" => "wire",
        "Bus" => "bus",
        "Notes" => "polyline",
        _ => return Err(line.error("unknown kind of line")),
    };
    if !line.takes("Line") {
        return Err(line.error("expected 'Line'"));
    }
    let mut width = "0".to_owned();
    let mut style = if kind == "polyline" { "dash" } else { "default" };
    let mut color = String::new();
    while let Some(word) = line.word() {
        match word {
            "width" => width = mm(line.mils()?),
            "style" => match line.need()? {
                "solid" => style = "solid",
                "dashed" => style = "dash",
                "dash_dot" => style = "dash_dot",
                "dotted" => style = "dot",
                _ => {}
            },
            // `rgb(150, 40, 191)`
            _ if word.starts_with("rgb") => {
                let (_, rest) = word.split_once('(').unwrap_or((word, ""));
                let mut all = rest.to_owned();
                while !all.contains(')') {
                    let Some(more) = line.word() else { break };
                    all.push_str(more);
                }
                let all = all.split(')').next().unwrap_or("").split(',');
                let mut parts = all.map(|p| p.trim().parse::<u8>().unwrap_or(0));
                let mut next = || parts.next().unwrap_or(0);
                let (r, g, b) = (next(), next(), next());
                let alpha = if word.starts_with("rgba") { next() as f64 / 255.0 } else { 1.0 };
                color = format!(" (color {r} {g} {b} {alpha})");
            }
            _ => {}
        }
    }
    let mut line = lines.need()?;
    let ([x, y], [u, v]) = (line.point()?.map(mm), line.point()?.map(mm));
    let stroke = format!("(stroke (width {width}) (type {style}){color})");
    Ok(format!("({kind} (pts (xy {x} {y}) (xy {u} {v})) {stroke} @)"))
}

fn read_entry(mut line: Line, lines: &mut Lines) -> Result<String, Error> {
    let kind = line.need()?;
    let mut line = lines.need()?;
    let ([x, y], [u, v]) = (line.point()?, line.point()?);
    let stroke = "(stroke (width 0) (type default))";
    let start = [x, y].map(mm);
    Ok(match kind {
        "Wire" => {
            let ([x, y], [w, h]) = (start, [u - x, v - y].map(mm));
            format!("(bus_entry (at {x} {y}) (size {w} {h}) {stroke} @)")
        }
        // KiCad turns those from bus to bus into a piece of a bus.
        "Bus" => {
            let ([x, y], [u, v]) = (start, [u, v].map(mm));
            format!("(bus (pts (xy {x} {y}) (xy {u} {v})) {stroke} @)")
        }
        _ => return Err(line.error("unknown kind of bus entry")),
    })
}

fn read_text(mut line: Line, lines: &mut Lines, version: i32) -> Result<String, Error> {
    let kind = line.need()?;
    let kind = match kind {
        "Notes" => "text",
        "Label" => "label",
        "HLabel" => "hierarchical_label",
        // The first version has no other global labels.
        "GLabel" if version == 1 => "hierarchical_label",
        "GLabel" => "global_label",
        _ => return Err(line.error("unknown kind of text")),
    };
    let at = line.point()?;
    let [x, y] = at.map(mm);
    let spin = line.number()?;
    let mut look = Look::sized(line.mils()?);
    let is_flag = kind.contains("al_label");
    // Flags count from the left, the others from the right.
    let (angle, across) = match (spin, is_flag) {
        (0, true) | (2, false) => (180, 'R'),
        (1, _) => (90, 'L'),
        (3, _) => (270, 'R'),
        _ => (0, 'L'),
    };
    look.across = Some(across);
    look.upright = (!is_flag).then_some('B');
    // Plain text has no direction of its own, only one to grow in.
    let angle = if kind == "text" { angle % 180 } else { angle };
    let shape = match is_flag {
        true => match line.need()? {
            "Input" => " (shape input)",
            "Output" => " (shape output)",
            "BiDi" => " (shape bidirectional)",
            "3State" => " (shape tri_state)",
            "UnSpc" => " (shape passive)",
            _ => return Err(line.error("unknown shape of a label")),
        },
        false => "",
    };
    if version > 1 && !line.is_empty() {
        look.italic = line.need()?.eq_ignore_ascii_case("Italic");
        look.bold = !line.is_empty() && line.number()? != 0;
    }
    let text = modern_overbars(&lines.need()?.rest().replace("\\n", "\n"));
    let text = quote(&text);
    let head = format!("({kind} {text}{shape} (at {x} {y} {angle}) {}", look.write());
    Ok(match kind {
        "text" => {
            format!("(text {text} (exclude_from_sim no) (at {x} {y} {angle}) {} @)", look.write())
        }
        "global_label" => {
            let mut sheets = Field::new("Intersheetrefs");
            sheets.text = "${INTERSHEET_REFS}".to_owned();
            sheets.look.hidden = true;
            sheets.at = at;
            format!("{head} {} @)", sheets.write())
        }
        _ => head + " @)",
    })
}

fn read_picture(lines: &mut Lines) -> Result<Option<String>, Error> {
    let (mut at, mut scale, mut file) = (["0".to_owned(), "0".to_owned()], 1.0, Vec::new());
    loop {
        let mut line = lines.need()?;
        match line.word().unwrap_or("") {
            "Pos" => at = line.point()?.map(mm),
            "Scale" => {
                // Some systems wrote a comma.
                let all = line.need()?.replace(',', ".");
                scale = all.parse().ok().filter(|s: &f64| s.is_normal()).unwrap_or(1.0);
            }
            "Data" => loop {
                let mut line = lines.need()?;
                if line.takes("EndData") {
                    break;
                }
                while let Some(byte) = line.word().filter(|w| !w.starts_with('$')) {
                    let byte = u8::from_str_radix(byte, 16);
                    file.push(byte.map_err(|_| line.error("broken picture"))?);
                }
            },
            "$EndBitmap" => break,
            _ => {}
        }
    }
    // The sizes were meant for 300 pixels per inch, whatever the picture says.
    let data = base64(&file);
    let Some(picture) = Picture::parse(file) else { return Ok(None) };
    let scale = scale * picture.per_inch as f64 / 300.0;
    let [x, y] = at;
    Ok(Some(format!("(image (at {x} {y}) (scale {scale}) @ (data {}))", quote(&data))))
}

fn base64(data: &[u8]) -> String {
    const ALL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for three in data.chunks(3) {
        let bits = (0..3).fold(0, |sum, i| sum << 8 | *three.get(i).unwrap_or(&0) as usize);
        for i in 0..4 {
            let digit = ALL[bits >> (18 - 6 * i) & 63] as char;
            out.push(if i <= three.len() { digit } else { '=' });
        }
    }
    out
}

fn read_sheet(lines: &mut Lines) -> Result<Sheet, Error> {
    let mut sheet = Sheet { sizes: [60 * MIL; 2], ..Sheet::default() };
    let (mut beside, mut above) = (0, 0);
    loop {
        let mut line = lines.need()?;
        let Some(word) = line.word() else { continue };
        match word {
            "$EndSheet" => break,
            "S" => (sheet.at, sheet.size) = (line.point()?, line.point()?),
            "U" => sheet.id = long_id(line.need()?),
            "F0" => (sheet.name, sheet.sizes[0]) = (line.quoted()?, line.mils()?),
            "F1" => (sheet.file, sheet.sizes[1]) = (line.quoted()?, line.mils()?),
            _ if word.starts_with('F') => {
                let text = quote(&modern_overbars(&line.quoted()?));
                let kind = match line.letter()? {
                    'I' => "input",
                    'O' => "output",
                    'B' => "bidirectional",
                    'T' => "tri_state",
                    'U' => "passive",
                    _ => return Err(line.error("unknown type of a sheet pin")),
                };
                let side = line.letter()?;
                let mut at = line.point()?;
                let mut look = Look::sized(line.mils()?);
                let ([x, y], [w, h]) = (sheet.at, sheet.size);
                // They stick to the edge, whatever the file says.
                let (angle, across) = match side {
                    'L' => (180, 'L'),
                    'R' => (0, 'R'),
                    'T' => (90, 'R'),
                    'B' => (270, 'L'),
                    _ => return Err(line.error("unknown side of a sheet")),
                };
                match side {
                    'L' => at[0] = x,
                    'R' => at[0] = x + w,
                    'T' => at[1] = y,
                    _ => at[1] = y + h,
                }
                *(if "LR".contains(side) { &mut beside } else { &mut above }) += 1;
                look.across = Some(across);
                let ([x, y], look) = (at.map(mm), look.write());
                sheet.pins.push(format!("(pin {text} {kind} (at {x} {y} {angle}) @ {look})"));
            }
            _ => {}
        }
    }
    sheet.is_upright = above > 0 && beside == 0;
    Ok(sheet)
}

/// The last is new in KiCad 8.
const NAMES: [&str; 5] = ["Reference", "Value", "Footprint", "Datasheet", "Description"];

fn read_part(lines: &mut Lines, version: i32) -> Result<Part, Error> {
    let mut part = Part {
        symbol: String::new(),
        unit: 1,
        body: 1,
        id: String::new(),
        at: [0, 0],
        turn: "0)",
        fields: NAMES.map(Field::new).to_vec(),
        places: Vec::new(),
    };
    part.fields[2..].iter_mut().for_each(|f| f.look.hidden = true);
    let mut fields: Vec<(usize, [i32; 2])> = Vec::new();
    let mut matrix = [1, 0, 0, 1];
    loop {
        let mut line = lines.need()?;
        let word = line.peek();
        match word {
            "" => continue,
            "$EndComp" => break,
            // The first is the place once more, then comes how the symbol is turned.
            _ if word.starts_with(|c: char| c.is_ascii_digit() || c == '-') => {
                let mut line = lines.need()?;
                let mut next = |sign: i32| Ok(sign * line.number()?);
                matrix = [next(1)?, next(-1)?, next(1)?, next(-1)?];
                continue;
            }
            _ => line.word(),
        };
        match word {
            "L" => part.symbol = line.need()?.replace('~', " "),
            "U" => {
                part.unit = line.number()?.max(1);
                part.body = line.number()?.max(1);
                part.id = line.word().map_or(String::new(), long_id);
            }
            "P" => part.at = line.point()?,
            "AR" => part.places.extend(read_place(&mut line)?),
            "F" => {
                let (i, f, at) = read_field(&mut line, version, &part)?;
                fields.push((i, at));
                match i < part.fields.len() {
                    true => part.fields[i] = f,
                    false => part.fields.push(f),
                }
            }
            _ => return Err(line.error("unknown part of a symbol")),
        }
    }
    part.turn = turn(matrix).ok_or_else(|| lines.error("the symbol is turned in no known way"))?;
    let [x, y] = part.at;
    // Those that the file does not have are where the symbol is.
    for f in &mut part.fields {
        f.at = [x, y];
    }
    for (i, at) in fields {
        // Places of fields are turned like the symbol, which has y up.
        let [a, b, c, d] = matrix;
        let (u, v) = (at[0] - x, y - at[1]);
        part.fields[i].at = [x + a * u + b * v, y + c * u + d * v];
    }
    Ok(part)
}

/// `AR Path="/4B3A1333/4B3A12F4" Ref="C1"  Part="1"`.
fn read_place(line: &mut Line) -> Result<Option<Place>, Error> {
    let mut all = [String::new(), String::new(), String::new()];
    for (key, value) in ["Path=", "Ref=", "Part="].into_iter().zip(&mut all) {
        line.skip(key)?;
        *value = line.quoted()?;
    }
    let [path, reference, unit] = all;
    let mut path: Vec<String> = path.split('/').filter(|p| !p.is_empty()).map(long_id).collect();
    path.pop();
    let unit = unit.trim().parse().map_err(|_| line.error("expected a number"))?;
    Ok(Some(Place { path, reference, unit }))
}

/// `F 0 "C10" H 6800 2800 50  0000 L CNN "Name"`. Gives which field it is, and its place.
fn read_field(
    line: &mut Line,
    version: i32,
    part: &Part,
) -> Result<(usize, Field, [i32; 2]), Error> {
    let number = line.number()?.max(0) as usize;
    let mut f = Field::new("");
    f.text = line.quoted()?.trim_end().to_owned();
    if f.text == "~" {
        f.text.clear();
    }
    f.turned = line.letter()? == 'V';
    let at = line.point()?;
    f.look.size = line.mils()?;
    f.look.hidden = line.need()?.bytes().any(|b| b != b'0');
    if version > 1 {
        f.look.across = Some(line.letter()?);
        read_style(line.need()?, &mut f.look);
        f.name = line.quoted()?;
    }
    if number < 4 {
        f.name = NAMES[number].to_owned();
        return Ok((number, f, at));
    }
    if f.name.is_empty() {
        f.name = format!("Field{number}");
    }
    Ok((part.fields.len(), f, at))
}

/// The angle and mirror for a matrix. There are more ways to say the same, and this is KiCad's.
fn turn(matrix: [i32; 4]) -> Option<&'static str> {
    Some(match matrix {
        [1, 0, 0, 1] => "0)",
        [0, 1, -1, 0] => "90)",
        [-1, 0, 0, -1] => "180)",
        [0, -1, 1, 0] => "270)",
        [1, 0, 0, -1] => "0) (mirror x)",
        [0, 1, 1, 0] => "90) (mirror x)",
        [0, -1, -1, 0] => "270) (mirror x)",
        [-1, 0, 0, 1] => "0) (mirror y)",
        _ => return None,
    })
}
