use std::borrow::Cow;

pub(crate) fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\n' | b'\r' | b'\t' | 0)
}

/// True if `s` reads back as exactly one unquoted token.
pub fn is_atom(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(['"', '#'])
        && !s.bytes().any(|b| is_space(b) || b == b'(' || b == b')')
}

/// Escapes a value the way KiCad's `OUTPUTFORMATTER::Quotes` does.
pub fn escape(value: &str) -> Cow<'_, str> {
    if !value
        .bytes()
        .any(|b| matches!(b, b'\n' | b'\r' | b'\\' | b'"'))
    {
        return Cow::Borrowed(value);
    }
    let mut out = String::with_capacity(value.len() + 8);
    for c in value.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c => out.push(c),
        }
    }
    Cow::Owned(out)
}

/// Resolves the escapes KiCad's lexer knows. Hex and octal escapes name single bytes, so a
/// sequence of them can spell one UTF-8 character.
pub fn unescape(raw: &str) -> Cow<'_, str> {
    let Some(first) = memchr::memchr(b'\\', raw.as_bytes()) else {
        return Cow::Borrowed(raw);
    };
    let src = raw.as_bytes();
    let mut out = Vec::with_capacity(src.len());
    out.extend_from_slice(&src[..first]);
    let mut i = first;
    while i < src.len() {
        if src[i] != b'\\' {
            out.push(src[i]);
            i += 1;
            continue;
        }
        i += 1;
        let Some(&c) = src.get(i) else { break };
        i += 1;
        let digits = |from: usize, max: usize, radix: u32| {
            src[from..]
                .iter()
                .take(max)
                .take_while(|b| (**b as char).is_digit(radix))
                .fold((0u32, 0usize), |(v, n), b| {
                    (v * radix + (*b as char).to_digit(radix).unwrap_or(0), n + 1)
                })
        };
        match c {
            b'"' | b'\\' => out.push(c),
            b'a' => out.push(0x07),
            b'b' => out.push(0x08),
            b'f' => out.push(0x0c),
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'v' => out.push(0x0b),
            b'x' => {
                let (v, n) = digits(i, 2, 16);
                out.push(if n > 0 { v as u8 } else { b'x' });
                i += n;
            }
            _ => {
                i -= 1;
                let (v, n) = digits(i, 3, 8);
                out.push(if n > 0 { v as u8 } else { b'\\' });
                i += n;
            }
        }
    }
    Cow::Owned(
        String::from_utf8(out)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_round_trip() {
        for s in [
            "",
            "plain",
            "a\"b",
            "back\\slash",
            "two\nlines\r",
            "\\\"",
            "µ Ω",
        ] {
            assert_eq!(unescape(&escape(s)), s);
        }
    }

    #[test]
    fn reads_every_escape_kicad_reads() {
        assert_eq!(unescape(r"\a\b\f\t\v"), "\x07\x08\x0c\t\x0b");
        assert_eq!(unescape(r"\x41\x4"), "A\x04");
        assert_eq!(unescape(r"\101\0"), "A\0");
        assert_eq!(unescape(r"\xc2\xb5"), "µ");
        assert_eq!(unescape(r"\xg \q"), r"xg \q");
    }
}
