//! Pieces of files as KiCad has them since version 6.

use ecad_sexpr::escape;
use std::fmt::Write;

/// A thousandth of an inch in steps of 100 nm, which is the grid of schematic files.
pub const MIL: i32 = 254;

/// A length in steps of 100 nm, in mm.
pub fn mm(steps: i32) -> String {
    let (whole, part) = (steps.unsigned_abs() / 10_000, steps.unsigned_abs() % 10_000);
    let mut out = format!("{}{whole}.{part:04}", if steps < 0 { "-" } else { "" });
    out.truncate(out.trim_end_matches('0').trim_end_matches('.').len());
    out
}

pub fn quote(text: &str) -> String {
    format!("\"{}\"", escape(text))
}

/// How a text looks. The default is centered, as files leave that out.
#[derive(Debug, Clone, Copy, Default)]
pub struct Look {
    /// In steps of 100 nm.
    pub size: i32,
    pub bold: bool,
    pub italic: bool,
    /// `L` or `R`, `T` or `B`. Others are in the middle.
    pub across: Option<char>,
    pub upright: Option<char>,
    pub hidden: bool,
}

impl Look {
    pub fn sized(size: i32) -> Look {
        Look { size, ..Look::default() }
    }

    pub fn write(&self) -> String {
        let size = mm(self.size);
        let mut out = format!("(effects (font (size {size} {size})");
        out.push_str(if self.bold { " (bold yes)" } else { "" });
        out.push_str(if self.italic { " (italic yes)" } else { "" });
        out.push(')');
        let across = match self.across {
            Some('L') => " left",
            Some('R') => " right",
            _ => "",
        };
        let upright = match self.upright {
            Some('T') => " top",
            Some('B') => " bottom",
            _ => "",
        };
        if !across.is_empty() || !upright.is_empty() {
            write!(out, " (justify{across}{upright})").unwrap();
        }
        out.push_str(if self.hidden { " (hide yes))" } else { ")" });
        out
    }
}

/// A field of a symbol or a sheet.
#[derive(Debug, Clone)]
pub struct Field {
    pub name: String,
    pub text: String,
    pub at: [i32; 2],
    pub turned: bool,
    pub look: Look,
}

impl Field {
    pub fn new(name: &str) -> Field {
        let (name, text) = (name.to_owned(), String::new());
        Field { name, text, at: [0, 0], turned: false, look: Look::sized(50 * MIL) }
    }

    pub fn write(&self) -> String {
        let (x, y, angle) = (mm(self.at[0]), mm(self.at[1]), if self.turned { 90 } else { 0 });
        let (name, text) = (quote(&self.name), quote(&self.text));
        format!("(property {name} {text} (at {x} {y} {angle}) {})", self.look.write())
    }
}
