//! Names as people read them: `~{RESET}` has a bar over it.

use std::ops::Range;

/// Text without its marks, and the bytes of it that have a bar over them.
#[derive(Clone, PartialEq, Default, Debug)]
pub struct Name {
    pub text: String,
    pub bars: Vec<Range<usize>>,
}

/// `~{X}` puts a bar over X. `_{X}` and `^{X}` set it lower or higher, which small text leaves out.
pub fn read(marked: &str) -> Name {
    let mut out = Name::default();
    // What each open brace started: a bar from this byte, or nothing to draw.
    let mut open: Vec<Option<usize>> = Vec::new();
    let mut rest = marked;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        match c {
            '~' | '_' | '^' if after.starts_with('{') && after.contains('}') => {
                open.push((c == '~').then_some(out.text.len()));
                if c == '_' {
                    out.text.push('_');
                }
                rest = &after[1..];
                continue;
            }
            '}' if !open.is_empty() => {
                if let Some(Some(from)) = open.pop() {
                    out.bars.push(from..out.text.len());
                }
            }
            c => out.text.push(c),
        }
        rest = after;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_become_bars() {
        let n = read("HUB_~{WP}");
        assert_eq!(
            (n.text.as_str(), n.bars.as_slice()),
            ("HUB_WP", std::slice::from_ref(&(4..6)))
        );
        assert_eq!(read("SPI_{HUB}.~{CS0}").text, "SPI_HUB.CS0");
        assert_eq!(read("A~{B_{1}}").bars, vec![Range { start: 1, end: 4 }]);
    }

    #[test]
    fn other_braces_stay() {
        for plain in ["~X", "{A}", "a_{b", "D[0..7]", "~"] {
            assert_eq!(
                read(plain),
                Name {
                    text: plain.to_owned(),
                    bars: Vec::new()
                }
            );
        }
    }
}
