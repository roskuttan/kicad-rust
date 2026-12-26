//! Name patterns: `*` and `?`, and the regular expressions of net class assignments.

use fancy_regex::Regex;

/// Whether `text` fits `pattern`, where `*` is any run of characters and `?` any single one.
pub fn matches(pattern: &str, text: &str) -> bool {
    glob(pattern, text, |c| c)
}

pub fn matches_ignoring_case(pattern: &str, text: &str) -> bool {
    glob(pattern, text, upper)
}

pub fn is_pattern(s: &str) -> bool {
    s.contains(['*', '?'])
}

pub fn same_ignoring_case(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        return a.eq_ignore_ascii_case(b);
    }
    a.chars().map(lower).eq(b.chars().map(lower))
}

pub fn starts_ignoring_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let mut rest = s.chars();
    prefix.chars().all(|p| rest.next().is_some_and(|c| lower(c) == lower(p))).then_some(rest.as_str())
}

fn upper(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_uppercase();
    }
    let mut all = c.to_uppercase();
    all.next().filter(|_| all.next().is_none()).unwrap_or(c)
}

fn lower(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let mut all = c.to_lowercase();
    all.next().filter(|_| all.next().is_none()).unwrap_or(c)
}

fn glob(pattern: &str, text: &str, fold: impl Fn(char) -> char) -> bool {
    let (mut p, mut t) = (pattern.chars(), text.chars());
    // Where to start again when what follows the last `*` does not fit.
    let mut retry = None;
    loop {
        let Some(c) = t.clone().next() else {
            return p.all(|c| c == '*');
        };
        match p.next() {
            Some('*') => retry = Some((p.clone(), t.clone())),
            Some(w) if w == '?' || fold(w) == fold(c) => {
                t.next();
            }
            _ => {
                let Some((after_star, from)) = &mut retry else { return false };
                from.next();
                p = after_star.clone();
                t = from.clone();
            }
        }
    }
}

/// Tells which nets a net class is for.
#[derive(Clone, Debug)]
pub struct NetPattern {
    text: String,
    /// `None` if the pattern has no special characters or is no regular expression.
    regex: Option<Regex>,
}

impl NetPattern {
    pub fn new(text: &str) -> NetPattern {
        const SPECIAL: &str = ".*+?^${}()|[]/\\";
        let mut regex = None;
        if text.is_empty() || text.contains(|c| SPECIAL.contains(c)) {
            let start = if text.starts_with('^') { "" } else { "^" };
            let end = if text.ends_with('$') { "" } else { "$" };
            regex = Regex::new(&translate(&format!("{start}{text}{end}"))).ok();
        }
        NetPattern { text: text.to_owned(), regex }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The pattern counts both as a regular expression and as a plain one with `*` and `?`.
    pub fn matches(&self, net: &str) -> bool {
        matches(&self.text, net)
            || self.regex.as_ref().is_some_and(|r| {
                // `^a|b$` also finds things in the middle, which KiCad does not count.
                r.find(net).ok().flatten().is_some_and(|m| m.start() == 0)
            })
    }
}

/// Writes a regular expression for PCRE, which KiCad uses, the way Rust wants it. They differ in
/// what needs a backslash.
fn translate(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::with_capacity(pattern.len() + 8);
    let mut class_start = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match (c, class_start) {
            ('\\', _) => {
                out.push(c);
                i += 1;
                out.extend(chars.get(i));
            }
            ('[', None) => {
                out.push(c);
                if chars.get(i + 1) == Some(&'^') {
                    out.push('^');
                    i += 1;
                }
                class_start = Some(i + 1);
            }
            (']', Some(start)) if i > start => {
                out.push(c);
                class_start = None;
            }
            ('[', Some(_)) if chars.get(i + 1) == Some(&':') => out.push(c),
            ('[' | ']' | '&' | '~', Some(_)) => out.extend(['\\', c]),
            ('-', Some(_)) if chars.get(i + 1) == Some(&'-') => out.push_str("\\-"),
            ('{', None) if !is_repetition(&chars[i + 1..]) => out.push_str("\\{"),
            _ => out.push(c),
        }
        i += 1;
    }
    out
}

/// Whether what follows a brace is a count as in `{2}` or `{1,3}`.
fn is_repetition(rest: &[char]) -> bool {
    let Some(end) = rest.iter().position(|&c| c == '}') else { return false };
    let mut parts = rest[..end].split(|&c| c == ',');
    let digits = |p: &[char]| p.iter().all(char::is_ascii_digit);
    parts.next().is_some_and(|p| !p.is_empty() && digits(p))
        && parts.next().is_none_or(digits)
        && parts.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        assert!(matches("*", ""));
        assert!(matches("a*c?e", "abbcccde"));
        assert!(!matches("a*c?e", "abcde1"));
        assert!(matches("a**b", "ab"));
        assert!(!matches("", "a"));
        assert!(!matches("a?", "a"));
        assert!(!matches("vcc", "VCC"));
        assert!(matches_ignoring_case("v*", "VCC"));
        assert_eq!(starts_ignoring_case("${CLASS:x}", "${class:"), Some("x}"));
    }

    #[test]
    fn net_patterns() {
        let fits = |p: &str, net: &str| NetPattern::new(p).matches(net);
        assert!(fits("/CAN{slash}*", "/CAN{slash}H"));
        assert!(fits("/CAN{slash}H|/B", "/CAN{slash}H"));
        assert!(fits("VCC|GND", "GND"));
        assert!(!fits("VCC|GND", "AGND"));
        assert!(fits("(VCC|GND)", "GND"));
        assert!(fits("D\\d{1,2}", "D12"));
        assert!(fits("D[0-9]", "D[0-9]"));
        assert!(fits("D[[]1", "D[1"));
        assert!(fits("(?!GND).*", "VCC"));
        assert!(!fits("(?!GND).*", "GND"));
        assert!(!fits("VCC", "VCC1"));
        assert!(!fits("(", "GND"));
        assert!(fits("(", "("));
    }
}
