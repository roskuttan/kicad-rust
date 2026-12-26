//! The small notations KiCad uses inside names.

use std::borrow::Cow;

/// Hides the slashes of a name, because a slash in a net name separates sheets.
pub fn escape_net_name(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '/' => out.push_str("{slash}"),
            '\n' | '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// Turns `{slash}` and its relatives back into the characters they stand for.
pub fn unescape(s: &str) -> String {
    if s.len() <= 2 || !s.contains('{') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut before = '\0';
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        if c != '{' {
            out.push(c);
            before = c;
            continue;
        }
        let Some(end) = closing_brace(rest) else {
            out.push('{');
            out.push_str(&unescape(rest));
            return out;
        };
        let token = &rest[..end];
        rest = &rest[end + 1..];
        // `~{RESET}` and `${VAR}` are markup, not an escaped character.
        let known = (!matches!(before, '$' | '~' | '^' | '_')).then(|| character(token)).flatten();
        match known {
            Some(known) => out.push_str(known),
            None => {
                out.push('{');
                out.push_str(&unescape(token));
                out.push('}');
            }
        }
        before = '}';
    }
    out
}

/// Takes away what only raises or lowers letters: `V_{DD}` is called `VDD`, `IO_{3}` is `IO3` and `D^{+}`
/// is `D+`. Letters below a word stay apart from it, so `AVCC_{L}` is `AVCC_L`. The line above a name, as
/// in `~{CS}`, says something and stays.
pub fn level(s: &str) -> Cow<'_, str> {
    if !s.contains("_{") && !s.contains("^{") {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = ["_{", "^{"].iter().filter_map(|m| rest.find(m)).min() {
        let inner = &rest[at + 2..];
        // Not closed, so no notation.
        let Some(end) = closing_brace(inner) else { break };
        out.push_str(&rest[..at]);
        let word = out.rsplit(|c: char| !c.is_alphanumeric()).next().unwrap_or("");
        let is_word = word.chars().count() > 1 && !word.ends_with(['V', 'v']);
        if is_word && inner.starts_with(|c: char| c.is_alphabetic()) {
            out.push('_');
        }
        out.push_str(&level(&inner[..end]));
        rest = &inner[end + 1..];
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// Where the brace that was opened just before `s` closes.
pub fn closing_brace(s: &str) -> Option<usize> {
    let mut depth = 1;
    for (i, b) in s.bytes().enumerate() {
        match b {
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some(i);
        }
    }
    None
}

fn character(token: &str) -> Option<&'static str> {
    Some(match token {
        "dblquote" => "\"",
        "quote" => "'",
        "lt" => "<",
        "gt" => ">",
        "backslash" => "\\",
        "slash" => "/",
        "bar" => "|",
        "comma" => ",",
        "colon" => ":",
        "space" => " ",
        "dollar" => "$",
        "tab" => "\t",
        "return" => "\n",
        "brace" => "{",
        _ => return None,
    })
}

/// Rewrites `~RESET~`, as files before KiCad 6 have it, to `~{RESET}`.
pub fn modern_overbars(old: &str) -> String {
    if old == "~" || !old.contains('~') {
        return old.to_owned();
    }
    let mut out = String::with_capacity(old.len() + 2);
    let mut inside = false;
    let mut chars = old.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '~' {
            match chars.peek() {
                Some('~') => {
                    chars.next();
                    out.push_str(if chars.peek() == Some(&'{') { "~~{}" } else { "~" });
                }
                // Already in the new notation.
                Some('{') => return old.to_owned(),
                _ => {
                    out.push_str(if inside { "}" } else { "~{" });
                    inside = !inside;
                }
            }
            continue;
        }
        if inside && matches!(c, ' ' | '}' | ')') {
            out.push('}');
            inside = false;
        }
        out.push(c);
    }
    if inside {
        out.push('}');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slashes_go_and_come_back() {
        assert_eq!(escape_net_name("A/B\n"), "A{slash}B");
        assert_eq!(unescape("A{slash}B"), "A/B");
        assert_eq!(unescape("~{RD{slash}WR}"), "~{RD/WR}");
        assert_eq!(unescape("BUS{A B}"), "BUS{A B}");
    }

    #[test]
    fn letters_go_back_to_the_line() {
        for (name, plain) in [
            ("V_{DD}", "VDD"),
            ("V_{REFDQ}_H1", "VREFDQ_H1"),
            ("VOSNS3^{+}", "VOSNS3+"),
            ("~{HOLD}/IO_{3}", "~{HOLD}/IO3"),
            ("~{DQS_{L}}", "~{DQS_L}"),
            ("~{CS}_1", "~{CS}_1"),
            ("INTV_{CC3}", "INTVCC3"),
            ("DAC_R_{SET}", "DAC_RSET"),
            ("AVCC_{L}", "AVCC_L"),
            ("A_{", "A_{"),
        ] {
            assert_eq!(level(name), plain);
        }
    }

    #[test]
    fn old_overbars() {
        assert_eq!(modern_overbars("~RESET"), "~{RESET}");
        assert_eq!(modern_overbars("~RD~/WR"), "~{RD}/WR");
        assert_eq!(modern_overbars("~{RD}"), "~{RD}");
        assert_eq!(modern_overbars("a~~b"), "a~b");
    }
}
