//! Lines of a file: values with `~` between them, and what is inside of parts.

use ecad_geom::{Angle, Nm, Pt, round};

/// Lengths are in units of 10 mil.
pub const UNIT: f64 = 254_000.0;

/// What stands between the lines of a part.
const INSIDE: &str = "#@$";

/// A line of the file. Newer files have more values at the end.
#[derive(Clone, Debug, Default)]
pub struct Record<'a> {
    fields: Vec<&'a str>,
}

impl<'a> Record<'a> {
    pub fn new(line: &'a str) -> Record<'a> {
        Record { fields: line.split('~').collect() }
    }

    pub fn kind(&self) -> &'a str {
        self.text(0)
    }

    pub fn len(&self) -> usize {
        self.fields.len()
    }

    /// The value at a place, without spaces around it. Empty if there is none.
    pub fn text(&self, at: usize) -> &'a str {
        self.fields.get(at).map_or("", |f| f.trim())
    }

    pub fn number(&self, at: usize) -> Option<f64> {
        number(self.text(at))
    }

    pub fn length(&self, at: usize) -> Option<Nm> {
        self.number(at).map(length)
    }

    /// How large a pad or its hole is.
    pub fn size(&self, at: usize) -> Option<Nm> {
        self.length(at).map(|v| v.clamp(-LARGEST, LARGEST))
    }

    pub fn angle(&self, at: usize) -> Angle {
        Angle(self.number(at).unwrap_or(0.0)).normalized()
    }

    pub fn yes(&self, at: usize) -> bool {
        matches!(self.text(at), "1" | "Y" | "yes" | "true")
    }

    /// Everything from one value on, for texts that have a `~` in them.
    pub fn rest(&self, from: usize) -> String {
        self.fields.get(from..).unwrap_or_default().join("~")
    }
}

/// A part with the lines in it.
pub struct Group<'a> {
    pub head: Record<'a>,
    pub lines: Vec<&'a str>,
}

impl<'a> Group<'a> {
    pub fn new(line: &'a str) -> Group<'a> {
        let mut all = line.split(INSIDE);
        let head = Record::new(all.next().unwrap_or_default());
        Group { head, lines: all.filter(|l| !l.is_empty()).collect() }
    }
}

/// A number as JavaScript wrote it. What is not one has no value.
pub fn number(text: &str) -> Option<f64> {
    let text = text.trim();
    let end = text.trim_end_matches("px").trim_end_matches("pt");
    end.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// How far from zero something may be, so that all distances still have a number. The largest
/// sheets reach 1.2 m to the right and 0.9 m up, and only damaged files have more.
pub const FAR: (f64, f64) = (-0.9e9, 1.2e9);
/// No pad is larger.
pub const LARGEST: Nm = 400_000_000;

pub fn length(value: f64) -> Nm {
    round((value * UNIT).clamp(FAR.0, FAR.1))
}

/// Names with their values, as `name`value`name`value`.
pub fn pairs(text: &str) -> Vec<(String, String)> {
    let all: Vec<&str> = text.split('`').collect();
    let pair = |p: &[&str]| (p[0].trim().to_owned(), plain(p.get(1).copied().unwrap_or("")));
    all.chunks(2).map(pair).filter(|(name, _)| !name.is_empty()).collect()
}

pub fn find<'a>(all: &'a [(String, String)], name: &str) -> &'a str {
    all.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map_or("", |(_, v)| v.as_str())
}

/// A text without the marks that web pages need.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let known =
            rest[1..].char_indices().take(9).find(|(_, c)| *c == ';').and_then(|(end, _)| {
                let name = &rest[1..1 + end];
                let c = match name {
                    "amp" => '&',
                    "lt" => '<',
                    "gt" => '>',
                    "quot" => '"',
                    "apos" => '\'',
                    "nbsp" => ' ',
                    _ => {
                        let code = name.strip_prefix('#')?;
                        let hex = code.strip_prefix(['x', 'X']).map(|h| u32::from_str_radix(h, 16));
                        char::from_u32(hex.unwrap_or_else(|| code.parse()).ok()?)?
                    }
                };
                Some((c, end + 2))
            });
        let (c, length) = known.unwrap_or(('&', 1));
        out.push(c);
        rest = &rest[length..];
    }
    out + rest
}

/// The bytes of a file that was written into a text.
pub fn base64(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => continue,
        };
        bits = bits << 6 | u32::from(v);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    out
}

/// Where the drawing's own zero is.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Origin {
    pub x: f64,
    pub y: f64,
}

impl Origin {
    pub fn place(self, x: f64, y: f64) -> Pt {
        Pt { x: length(x - self.x), y: length(y - self.y) }
    }

    /// The place that two values of a line give.
    pub fn at(self, r: &Record, x: usize) -> Pt {
        self.place(r.number(x).unwrap_or(self.x), r.number(x + 1).unwrap_or(self.y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values() {
        let r = Record::new("VIA~ 10.5~20~2.4~GND~0.6px~gge1");
        assert_eq!((r.kind(), r.number(1), r.length(5)), ("VIA", Some(10.5), Some(152_400)));
        assert_eq!((r.text(99), r.number(4), r.number(77)), ("", None, None));
        let o = Origin { x: 10.0, y: 30.0 };
        assert_eq!(o.at(&r, 1), Pt { x: 127_000, y: -2_540_000 });
        let g = Group::new("LIB~1~2~package`R&amp;D`pre`R?`~90#@$PAD~RECT#@$TEXT~P");
        assert_eq!((g.head.angle(4).0, g.lines.len()), (90.0, 2));
        let p = pairs(g.head.text(3));
        assert_eq!((find(&p, "Package"), find(&p, "pre"), find(&p, "x")), ("R&D", "R?", ""));
        assert_eq!(plain("a &lt; b &#937; &x; & c"), "a < b Ω &x; & c");
        assert_eq!((base64("SGVs\nbG8="), base64("SGk")), (b"Hello".to_vec(), b"Hi".to_vec()));
    }
}
