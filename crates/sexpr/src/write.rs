//! KiCad's file layout. This is a port of `KICAD_FORMAT::Prettify`, driven by the tree instead of
//! by characters. Line breaks depend on the running column, so the quirks are kept on purpose:
//! a file saved here has to be the same file, byte for byte, as one saved by KiCad.

use crate::{Doc, Kind, NONE};

/// KiCad has three layouts for the same tokens.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Style {
    #[default]
    Normal,
    /// `font`, `stroke`, `fill` and similar lists stay on one line.
    CompactText,
    /// Library tables: one row per library.
    LibraryTable,
}

const XY_COLUMN_LIMIT: usize = 99;
const TOKEN_WRAP: usize = 72;

struct Writer {
    out: String,
    style: Style,
    depth: usize,
    column: usize,
    after_open: bool,
    after_close: bool,
    multi_line: bool,
    in_xy: bool,
    in_short: bool,
    short_depth: usize,
    in_row: bool,
    row_depth: usize,
}

impl Writer {
    fn newline(&mut self) {
        self.out.push('\n');
        for _ in 0..self.depth {
            self.out.push('\t');
        }
        self.column = self.depth;
    }

    fn open(&mut self, head: &str, first_is_followed_by_space: bool) {
        let is_xy = head == "xy" && first_is_followed_by_space;
        let word = &head[..head.bytes().take_while(u8::is_ascii_alphabetic).count()];
        let is_short = self.style == Style::CompactText
            && matches!(
                word,
                "font" | "stroke" | "fill" | "teardrop" | "offset" | "rotate" | "scale"
            );
        let is_row = self.style == Style::LibraryTable && word == "lib";

        if self.out.is_empty() || self.out.ends_with('\n') {
            self.out.push('(');
            self.column += 1;
        } else if (self.in_xy && is_xy && self.column < XY_COLUMN_LIMIT)
            || self.in_short
            || self.in_row
        {
            self.out.push_str(" (");
            self.column += 2;
        } else {
            self.newline();
            self.out.push('(');
            self.column += 1;
        }

        self.in_xy = is_xy;
        if is_short {
            self.in_short = true;
            self.short_depth = self.depth;
        } else if is_row {
            self.in_row = true;
            self.row_depth = self.depth;
        }
        self.depth += 1;
        self.after_open = true;
        self.after_close = false;
    }

    fn close(&mut self) {
        self.depth -= 1;
        if self.in_short {
            self.out.push(')');
            self.column += 1;
        } else if self.in_row && self.depth == self.row_depth {
            self.out.push(')');
            self.in_row = false;
        } else if self.after_close || self.multi_line {
            self.newline();
            self.out.push(')');
            self.column += 1;
            self.multi_line = false;
        } else {
            self.out.push(')');
            self.column += 1;
        }
        if self.short_depth == self.depth {
            self.in_short = false;
            self.short_depth = 0;
        }
        self.after_open = false;
        self.after_close = true;
    }

    fn token(&mut self, raw: &str, quoted: bool) {
        if !self.after_open {
            if self.in_xy || self.column < TOKEN_WRAP {
                self.out.push(' ');
                self.column += 1;
            } else if self.in_short || self.in_row {
                self.out.push(' ');
            } else {
                self.newline();
                self.multi_line = true;
            }
        }
        if quoted {
            self.out.push('"');
            self.out.push_str(raw);
            self.out.push('"');
            self.column += raw.len() + 2;
        } else {
            self.out.push_str(raw);
            self.column += raw.len();
        }
        self.after_open = false;
        self.after_close = false;
    }
}

pub(crate) fn write(doc: &Doc, style: Style) -> String {
    let mut w = Writer {
        out: String::with_capacity(doc.text.len() + doc.text.len() / 8),
        style,
        depth: 0,
        column: 0,
        after_open: false,
        after_close: false,
        multi_line: false,
        in_xy: false,
        in_short: false,
        short_depth: 0,
        in_row: false,
        row_depth: 0,
    };
    for c in &doc.comments {
        w.out.push_str(c);
        w.out.push('\n');
    }

    // Next node to visit in each open list.
    let mut stack: Vec<u32> = Vec::with_capacity(32);
    let mut next = doc.root.0;
    loop {
        if next == NONE {
            let Some(after) = stack.pop() else { break };
            w.close();
            next = after;
            continue;
        }
        let n = &doc.nodes[next as usize];
        let raw = &doc.text[n.start as usize..n.end as usize];
        match n.kind {
            Kind::List => {
                let first = doc.nodes.get(n.first as usize);
                let head = match first {
                    Some(f) if f.kind == Kind::Atom => &doc.text[f.start as usize..f.end as usize],
                    _ => "",
                };
                w.open(head, first.is_some_and(|f| f.next != NONE));
                // The root has no siblings that belong to this document.
                stack.push(if stack.is_empty() { NONE } else { n.next });
                next = n.first;
            }
            Kind::Atom => {
                w.token(raw, false);
                next = n.next;
            }
            Kind::Str => {
                w.token(raw, true);
                next = n.next;
            }
        }
    }
    w.out.push('\n');
    w.out
}
