//! What is written in the attributes.

use crate::xml::Node;
use ecad_geom::{HAlign, Nm, Pt, VAlign, pt};

/// How far from the origin something may be. Only damaged files have more than a metre.
const FAR: f64 = 1e9;

/// Places are in millimetres.
pub fn nm(mm: f64) -> Nm {
    (mm * 1e6).round().clamp(-FAR, FAR) as Nm
}

impl Node {
    pub fn number(&self, name: &str) -> Option<f64> {
        self.get(name)?.trim().parse().ok().filter(|v: &f64| v.is_finite())
    }

    pub fn int(&self, name: &str) -> Option<i64> {
        self.number(name).map(|v| v as i64)
    }

    pub fn length(&self, name: &str) -> Option<Nm> {
        self.number(name).map(nm)
    }

    /// A place. The y axis points up there.
    pub fn place(&self, x: &str, y: &str) -> Pt {
        pt(self.length(x).unwrap_or(0), -self.length(y).unwrap_or(0))
    }

    pub fn at(&self) -> Pt {
        self.place("x", "y")
    }

    pub fn yes(&self, name: &str) -> Option<bool> {
        self.get(name).map(|v| v == "yes")
    }

    pub fn rot(&self) -> Rot {
        self.get("rot").map_or(Rot::default(), Rot::parse)
    }

    pub fn layer(&self) -> u32 {
        self.int("layer").and_then(|l| u32::try_from(l).ok()).unwrap_or(0)
    }

    pub fn align(&self) -> (HAlign, VAlign) {
        align(self.get("align").unwrap_or("bottom-left"))
    }
}

/// How something is turned, such as `SMR90`. It is first mirrored and then turned, against the
/// clock as one sees it from its own side.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rot {
    pub degrees: f64,
    pub mirror: bool,
    /// Texts may stand upside down.
    pub spin: bool,
}

impl Rot {
    pub fn parse(s: &str) -> Rot {
        let letters = s.trim_end_matches(|c: char| !c.is_ascii_alphabetic());
        let degrees = s[letters.len()..].trim().parse().ok().filter(|v: &f64| v.is_finite());
        Rot {
            degrees: degrees.unwrap_or(0.0).rem_euclid(360.0),
            mirror: letters.contains('M'),
            spin: letters.contains('S'),
        }
    }
}

fn align(s: &str) -> (HAlign, VAlign) {
    let h = match s {
        _ if s.ends_with("left") => HAlign::Left,
        _ if s.ends_with("right") => HAlign::Right,
        _ => HAlign::Center,
    };
    let v = match s {
        _ if s.starts_with("top") => VAlign::Top,
        _ if s.starts_with("bottom") => VAlign::Bottom,
        _ => VAlign::Center,
    };
    (h, v)
}

/// A length with its unit, such as `8mil`.
pub fn with_unit(s: &str) -> Option<Nm> {
    let number = s.trim().trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let v: f64 = number.trim().parse().ok().filter(|v: &f64| v.is_finite())?;
    let mm = match s.trim()[number.len()..].to_ascii_lowercase().as_str() {
        "mil" => v * 0.0254,
        "inch" => v * 25.4,
        "mic" => v / 1000.0,
        // Without a unit they are in Eagle's oldest one.
        "" => v / 10_000.0,
        _ => v,
    };
    Some(nm(mm))
}

/// Text in KiCad's way: an exclamation mark starts a bar over the letters and ends it, and a
/// backslash takes the meaning from the next letter.
pub fn text(s: &str) -> String {
    let mut out = String::new();
    let mut barred: Option<String> = None;
    let close = |out: &mut String, barred: &mut Option<String>| {
        if let Some(b) = barred.take().filter(|b| !b.is_empty()) {
            *out += &format!("~{{{b}}}");
        }
    };
    let mut letters = s.chars().peekable();
    while let Some(c) = letters.next() {
        let c = match c {
            '\\' => match letters.next() {
                Some(c) => c,
                None => break,
            },
            '!' if barred.is_some() => {
                close(&mut out, &mut barred);
                continue;
            }
            // One at the end of a word is only an exclamation mark.
            '!' if letters.peek().is_some_and(|c| !" )]}'\"!\n".contains(*c)) => {
                barred = Some(String::new());
                continue;
            }
            ',' | '\n' if barred.is_some() => {
                close(&mut out, &mut barred);
                c
            }
            c => c,
        };
        let variable = matches!(c, '$' | '@') && letters.peek() == Some(&'{');
        let to = barred.as_mut().unwrap_or(&mut out);
        if variable {
            to.push('\\');
        }
        to.push(c);
    }
    close(&mut out, &mut barred);
    out
}

/// The name of a net.
pub fn net(s: &str) -> String {
    ecad_sexpr::markup::escape_net_name(text(s).trim())
}

/// Texts such as `>NAME` show a value. Gives its name in upper case.
pub fn placeholder(s: &str) -> Option<String> {
    let name = s.trim().strip_prefix('>')?;
    let fits = |c: char| c.is_alphanumeric() || "_-.#$/+".contains(c);
    (!name.is_empty() && name.chars().all(fits)).then(|| name.to_uppercase())
}

/// Descriptions are written as web pages. This is only their text.
pub fn description(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some((before, after)) = rest.split_once('<') {
        out += before;
        let known = after.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/');
        match after.split_once('>').filter(|_| known) {
            Some((tag, after)) => {
                let tag = tag.trim_start_matches('/').to_lowercase();
                let name = tag.split(|c: char| !c.is_alphanumeric()).next().unwrap_or("");
                if ["p", "br", "li", "ul", "ol", "tr", "td", "h1", "h2", "h3"].contains(&name) {
                    out.push(' ');
                }
                rest = after;
            }
            None => {
                out.push('<');
                rest = after;
            }
        }
    }
    out += rest;
    for (name, letter) in
        [("&nbsp;", " "), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&amp;", "&")]
    {
        out = out.replace(name, letter);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotations() {
        let rot = |degrees, mirror, spin| Rot { degrees, mirror, spin };
        assert_eq!(Rot::parse("R90"), rot(90.0, false, false));
        assert_eq!(Rot::parse("SMR22.5"), rot(22.5, true, true));
        assert_eq!(Rot::parse("MR0"), rot(0.0, true, false));
        assert_eq!(Rot::parse("junk"), Rot::default());
    }

    #[test]
    fn lengths() {
        assert_eq!(with_unit("8mil"), Some(203_200));
        assert_eq!(with_unit("0.35mm"), Some(350_000));
        assert_eq!(with_unit("1inch"), Some(25_400_000));
        assert_eq!(with_unit("x"), None);
    }

    #[test]
    fn texts() {
        assert_eq!(text("!RESET"), "~{RESET}");
        assert_eq!(text("!CS!/SCK"), "~{CS}/SCK");
        assert_eq!(text("!A,B"), "~{A},B");
        assert_eq!(text("Hello!"), "Hello!");
        assert_eq!(text("a\\!b\\\\"), "a!b\\");
        assert_eq!(text("${A}"), "\\${A}");
        assert_eq!(net("A/!B"), "A{slash}~{B}");
        assert_eq!(placeholder(">Name").as_deref(), Some("NAME"));
        assert_eq!(placeholder("> 5V max"), None);
        assert_eq!(description("<b>One</b><p>two &lt; 3\n"), "One two < 3");
    }
}
