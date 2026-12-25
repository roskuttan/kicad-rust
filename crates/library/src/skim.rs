use crate::SymbolInfo;
use std::collections::HashSet;

/// Finds the description, the keywords and the pads in the text of a footprint's file. This is
/// many times faster than to read all of it properly.
pub fn skim(text: &str) -> SymbolInfo {
    let after = |head: &str| -> String {
        let Some(at) = text.find(head) else { return String::new() };
        let rest = &text[at + head.len()..];
        let mut out = String::new();
        let mut letters = rest.chars();
        while let Some(c) = letters.next() {
            match c {
                '"' => break,
                '\\' => out.extend(letters.next()),
                c => out.push(c),
            }
        }
        out
    };
    let pads: HashSet<&str> = text
        .match_indices("(pad ")
        .filter_map(|(at, head)| text[at + head.len()..].split_whitespace().next())
        .filter(|n| *n != "\"\"")
        .collect();
    SymbolInfo {
        description: after("(descr \""),
        keywords: after("(tags \""),
        pins: pads.len(),
        units: 1,
        ..SymbolInfo::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_of_a_footprint_tells_what_it_is() {
        let text = r#"(footprint "A" (descr "3.5\" floppy") (tags "disk old")
            (pad "1" smd rect) (pad "1" smd rect) (pad 2 smd rect) (pad "" np_thru_hole circle))"#;
        let info = skim(text);
        assert_eq!(info.description, "3.5\" floppy");
        assert_eq!((info.keywords.as_str(), info.pins), ("disk old", 2));
    }
}
