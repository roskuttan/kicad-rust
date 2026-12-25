//! Names that stand for several nets: `D[0..7]` and `USB{DP DM}`.

/// Calls `f` for each net that a name stands for, or for the name itself if it is no bus.
pub fn for_each_member(name: &str, f: &mut impl FnMut(&str)) {
    if let Some(members) = vector(name) {
        members.iter().for_each(|m| f(m));
    } else if let Some(members) = group(name) {
        members.iter().for_each(|m| for_each_member(m, f));
    } else {
        f(name);
    }
}
/// A formatting mark, which makes the brace after it part of the name.
fn is_mark(c: Option<&char>) -> bool {
    matches!(c, Some('_' | '^' | '~'))
}

/// Reads through a name up to where `stop` says, and takes quotes and escaped spaces out of it.
struct Scan<'a> {
    chars: &'a [char],
    at: usize,
    quoted: bool,
}

impl Scan<'_> {
    /// The next character, and whether it stands for itself whatever it is.
    fn next(&mut self) -> Option<(char, bool)> {
        loop {
            let c = *self.chars.get(self.at)?;
            self.at += 1;
            let next = self.chars.get(self.at).copied();
            if c == '"' && (self.at < 2 || self.chars[self.at - 2] != '\\') {
                self.quoted = !self.quoted;
                continue;
            }
            return match (c, next) {
                ('\\', Some(n)) if self.quoted || n == ' ' => {
                    self.at += 1;
                    Some((n, true))
                }
                _ => Some((c, self.quoted)),
            };
        }
    }

    fn after_mark(&self) -> bool {
        self.at >= 2 && is_mark(self.chars.get(self.at - 2))
    }
}

/// The members of `D[0..7]`. The first number becomes the lower one.
fn vector(name: &str) -> Option<Vec<String>> {
    if !name.contains("..") {
        return None;
    }
    let chars: Vec<char> = name.chars().collect();
    let mut s = Scan { chars: &chars, at: 0, quoted: false };
    let mut prefix = String::new();
    let mut depth = 0;
    let mut mark_covers_name = false;
    loop {
        match s.next()? {
            (c, true) => prefix.push(c),
            ('{', _) if s.after_mark() => {
                depth += 1;
                prefix.push('{');
            }
            ('}', _) => {
                depth -= 1;
                prefix.push('}');
            }
            ('{' | ' ' | ']', _) => return None,
            ('[', _) => break,
            (c, _) => prefix.push(c),
        }
    }
    if depth > 0
        && let Some(brace) = prefix.rfind('{')
    {
        if brace + 1 == prefix.len() {
            // In `D_{[1..2]}` the mark is for the numbers.
            prefix.truncate(brace - 1);
        } else {
            mark_covers_name = true;
        }
    }
    let rest: String = chars[s.at..].iter().collect();
    let (range, tail) = rest.split_once(']')?;
    let (first, last) = range.split_once("..")?;
    let number = |s: &str| -> Option<u64> {
        s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse().ok()).flatten()
    };
    let (mut from, mut to) = (number(first)?, number(last)?);
    let padded = [first, last].iter().any(|n| n.len() > 1 && n.starts_with('0'));
    let width = if padded { first.len().max(last.len()) } else { 0 };
    let mut suffix = String::new();
    for c in tail.chars() {
        match c {
            '}' => {
                depth -= 1;
                if mark_covers_name {
                    suffix.push('}');
                }
            }
            '+' | '-' | 'P' | 'N' => suffix.push(c),
            _ => return None,
        }
    }
    if depth != 0 || from == to {
        return None;
    }
    if from > to {
        std::mem::swap(&mut from, &mut to);
    }
    // A typing mistake must not eat all memory.
    if to - from > 100_000 {
        return None;
    }
    Some((from..=to).map(|i| format!("{prefix}{i:0width$}{suffix}")).collect())
}

/// The members of `USB{DP DM}`. A member can be a bus itself.
fn group(name: &str) -> Option<Vec<String>> {
    if !name.contains('{') {
        return None;
    }
    let chars: Vec<char> = name.chars().collect();
    let mut s = Scan { chars: &chars, at: 0, quoted: false };
    let mut depth = 0;
    loop {
        match s.next()? {
            ('{', false) if s.after_mark() => depth += 1,
            ('{', false) => break,
            ('}', false) => depth -= 1,
            (' ' | '[' | ']', false) => return None,
            _ => {}
        }
    }
    if depth != 0 {
        return None;
    }
    let mut members = Vec::new();
    let mut member = String::new();
    let mut finish = |m: &mut String| {
        if !m.is_empty() {
            members.push(m.replace(' ', "\\ ").replace('/', "{slash}"));
            m.clear();
        }
    };
    loop {
        match s.next()? {
            (c, true) => member.push(c),
            ('{', _) if s.after_mark() => {
                depth += 1;
                member.push('{');
            }
            ('{', _) => return None,
            ('}', _) if depth > 0 => {
                depth -= 1;
                member.push('}');
            }
            ('}', _) => {
                finish(&mut member);
                return Some(members);
            }
            (' ' | ',', _) => finish(&mut member),
            (c, _) => member.push(c),
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    fn members(name: &str) -> Vec<String> {
        let mut all = Vec::new();
        for_each_member(name, &mut |m| all.push(m.to_owned()));
        all
    }

    #[test]
    fn expands() {
        assert_eq!(members("A[1..0]"), ["A0", "A1"]);
        assert_eq!(members("MEM{A[1..0] ~{CS}}"), ["A0", "A1", "~{CS}"]);
        assert_eq!(members("~{RESET}"), ["~{RESET}"]);
        assert_eq!(members("VCC"), ["VCC"]);
    }
}
