//! Which chips were compared with their data sheets.

use std::sync::LazyLock;

/// What was read, and of what.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Checked {
    /// The maker of the sheet, and its number or date.
    pub sheet: &'static str,
    /// What was compared.
    pub what: &'static str,
}

static TABLE: LazyLock<Vec<(Vec<&str>, Checked)>> = LazyLock::new(|| {
    let lines =
        include_str!("checked.txt").lines().filter(|l| !l.starts_with('#') && !l.is_empty());
    let read = |line: &'static str| {
        let parts: Vec<&str> = line.split('|').map(str::trim).collect();
        let [names, sheet, what] = parts[..] else { panic!("{line}") };
        (names.split_whitespace().collect(), Checked { sheet, what })
    };
    lines.map(read).collect()
});

/// The names are in capitals.
pub fn checked(names: &str) -> Option<Checked> {
    let is_edge = |c: char| c.is_whitespace() || matches!(c, '_' | '/' | '(' | ')' | ',');
    let fits = |word: &str, name: &str| {
        let is_same = |(w, n): (u8, u8)| w == n || n == b'#' && w.is_ascii_digit();
        // `LM35` is not the LM358.
        let ends = word.as_bytes().get(name.len()).is_none_or(|c| !c.is_ascii_digit());
        word.len() >= name.len() && ends && word.bytes().zip(name.bytes()).all(is_same)
    };
    let of = |word: &str| TABLE.iter().find(|(all, _)| all.iter().any(|n| fits(word, n)));
    names.split(is_edge).find_map(of).map(|(_, own)| *own)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_table_can_be_read() {
        assert!(super::checked("ULN2003ADR SOIC-16").is_some());
        assert_eq!(super::checked("ACME123"), None);
        assert!(super::TABLE.iter().all(|(names, own)| {
            !names.is_empty() && !own.sheet.is_empty() && !own.what.is_empty()
        }));
    }
}
