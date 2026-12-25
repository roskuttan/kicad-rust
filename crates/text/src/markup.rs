//! `~{bar}`, `_{sub}` and `^{super}`, which may be nested.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Overbar,
    Subscript,
    Superscript,
}

#[derive(PartialEq, Eq, Debug)]
pub enum Event<'a> {
    Text(&'a str),
    Open(Kind),
    Close,
}

/// Splits a line into runs. An opening that is never closed is ordinary text.
pub fn parse(s: &str) -> Vec<Event<'_>> {
    let b = s.as_bytes();
    // Find the pairs first. Trying each opening in turn would take exponential time on bad input.
    let mut open: Vec<(usize, Kind)> = Vec::new();
    let mut marks: Vec<(usize, Option<Kind>)> = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let kind = match b[i] {
            b'~' => Some(Kind::Overbar),
            b'_' => Some(Kind::Subscript),
            b'^' => Some(Kind::Superscript),
            _ => None,
        };
        if let (Some(kind), Some(b'{')) = (kind, b.get(i + 1)) {
            open.push((i, kind));
            i += 2;
            continue;
        }
        if b[i] == b'{' && !open.is_empty() {
            // `{slash}` and the like stay as they are, brace included.
            let name = b[i + 1..]
                .iter()
                .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_')
                .count();
            let is_name = name > 0 && !b[i + 1].is_ascii_digit();
            if is_name && b.get(i + 1 + name) == Some(&b'}') {
                i += name + 2;
                continue;
            }
        }
        if b[i] == b'}'
            && let Some((at, kind)) = open.pop()
        {
            marks.push((at, Some(kind)));
            marks.push((i, None));
        }
        i += 1;
    }
    marks.sort_unstable_by_key(|m| m.0);

    let mut out = Vec::new();
    let mut from = 0;
    for (at, kind) in marks {
        if at > from {
            out.push(Event::Text(&s[from..at]));
        }
        match kind {
            Some(kind) => {
                out.push(Event::Open(kind));
                from = at + 2;
            }
            None => {
                out.push(Event::Close);
                from = at + 1;
            }
        }
    }
    if from < s.len() {
        out.push(Event::Text(&s[from..]));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::Event::*;
    use super::Kind::*;
    use super::*;

    #[test]
    fn finds_pairs() {
        assert_eq!(parse("a"), [Text("a")]);
        assert_eq!(
            parse("~{RST}/x"),
            [Open(Overbar), Text("RST"), Close, Text("/x")]
        );
        assert_eq!(
            parse("~{a_{b}}"),
            [
                Open(Overbar),
                Text("a"),
                Open(Subscript),
                Text("b"),
                Close,
                Close
            ]
        );
        assert_eq!(
            parse("~{a^{b}"),
            [Text("~{a"), Open(Superscript), Text("b"), Close]
        );
        assert_eq!(
            parse("~{a{slash}b}"),
            [Open(Overbar), Text("a{slash}b"), Close]
        );
        assert_eq!(parse("{a} }"), [Text("{a} }")]);
    }

    #[test]
    fn bad_input_stays_fast() {
        let s = "~{".repeat(100_000);
        assert_eq!(parse(&s), [Text(&s)]);
    }
}
