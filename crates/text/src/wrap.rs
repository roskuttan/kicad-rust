use crate::advance;
use crate::markup::{self, Event, Kind};
use ecad_geom::{Nm, Pt};

/// Breaks the lines of `text` that are wider than `width` at spaces, where KiCad would. Text in
/// `~{}` and the like stays whole.
pub fn wrap(text: &str, width: Nm, size: Pt) -> String {
    let space = advance(" ", size) as i64;
    let mut out = String::with_capacity(text.len() + 8);
    let lines: Vec<&str> = text
        .strip_suffix('\n')
        .unwrap_or(text)
        .split('\n')
        .collect();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let (mut used, mut spaces) = (0i64, 0usize);
        let mut fresh = false;
        for word in words(line, size) {
            let mut gap = spaces as i64 * space;
            if spaces > 0 && used + gap + word.width > width as i64 {
                out.push('\n');
                (used, spaces, gap, fresh) = (0, 0, 0, true);
            }
            if word.text == " " {
                spaces += 1;
                continue;
            }
            // Spaces around a line break are dropped.
            if !std::mem::take(&mut fresh) {
                out.extend(std::iter::repeat_n(' ', spaces));
                used += gap;
            }
            let bare = word.text.strip_suffix(' ');
            out.push_str(bare.unwrap_or(&word.text));
            spaces = bare.is_some() as usize;
            used += word.width;
        }
    }
    out
}

struct Word {
    /// With the space that ends it, if any.
    text: String,
    width: i64,
}

fn words(line: &str, size: Pt) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    let mut add = |text: &str| {
        let bare = text.trim_end();
        let width = advance(if bare.is_empty() { text } else { bare }, size) as i64;
        match out.last_mut().filter(|w| !w.text.ends_with(' ')) {
            Some(last) => {
                last.text.push_str(text);
                last.width += width;
            }
            None => out.push(Word {
                text: text.to_owned(),
                width,
            }),
        }
    };
    let mut depth = 0;
    let mut marked = String::new();
    for event in markup::parse(line) {
        match event {
            Event::Text(t) if depth == 0 => t.split_inclusive(' ').for_each(&mut add),
            Event::Text(t) => marked.push_str(t),
            Event::Open(kind) => {
                depth += 1;
                marked.push_str(match kind {
                    Kind::Overbar => "~{",
                    Kind::Subscript => "_{",
                    Kind::Superscript => "^{",
                });
            }
            Event::Close => {
                depth -= 1;
                marked.push('}');
                if depth == 0 {
                    add(&std::mem::take(&mut marked));
                }
            }
        }
    }
    out
}
