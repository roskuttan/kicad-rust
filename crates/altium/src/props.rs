//! Records written as `|KEY=VALUE|KEY=VALUE|...`.

use ecad_geom::Nm;
use std::collections::HashMap;

/// One record. Keys are in upper case.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Props(HashMap<String, String>);

impl Props {
    pub fn parse(bytes: &[u8]) -> Props {
        let end = bytes.iter().rposition(|b| *b != 0).map_or(0, |i| i + 1);
        let mut map: HashMap<String, String> = HashMap::new();
        for part in bytes[..end].split(|b| *b == b'|') {
            let Some(eq) = part.iter().position(|b| *b == b'=') else { continue };
            let (key, value) = (latin(&part[..eq]).trim().to_uppercase(), &part[eq + 1..]);
            match key.strip_prefix("%UTF8%") {
                // The same value again, but with all letters.
                Some(key) => {
                    let value = String::from_utf8(value.to_vec()).unwrap_or_else(|_| latin(value));
                    map.insert(key.to_owned(), value);
                }
                None => {
                    let quoted = matches!(key.as_str(), "PATTERN" | "SOURCEFOOTPRINTLIBRARY");
                    let mut value = latin(value);
                    if !quoted {
                        value = value.replace('ÿ', " ");
                    }
                    map.entry(key).or_insert(value);
                }
            }
        }
        // Boards have a third way for such letters: their numbers.
        if map.get("UNICODE").is_some_and(|v| v == "EXISTS") {
            let wide: Vec<(String, String)> = map
                .iter()
                .filter_map(|(k, v)| {
                    let units: Option<Vec<u16>> =
                        v.split(',').map(|n| n.trim().parse().ok()).collect();
                    Some((
                        k.strip_prefix("UNICODE__")?.to_owned(),
                        String::from_utf16_lossy(&units?),
                    ))
                })
                .collect();
            map.extend(wide);
        }
        Props(map)
    }

    /// Keys have to be in upper case.
    pub fn of<K: Into<String>, V: Into<String>>(all: impl IntoIterator<Item = (K, V)>) -> Props {
        Props(all.into_iter().map(|(k, v)| (k.into(), v.into())).collect())
    }

    pub fn set(&mut self, key: &str, value: impl ToString) {
        self.0.insert(key.to_owned(), value.to_string());
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    pub fn has(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// Empty if it is not there.
    pub fn text(&self, key: &str) -> &str {
        self.get(key).unwrap_or("")
    }

    pub fn int(&self, key: &str) -> Option<i64> {
        let v = self.get(key)?.trim();
        v.parse().ok().or_else(|| v.parse::<f64>().ok().map(|v| v as i64))
    }

    pub fn number(&self, key: &str) -> Option<f64> {
        // Some versions use the decimal sign of the user's language.
        self.get(key)?.trim().replace(',', ".").parse().ok().filter(|v: &f64| v.is_finite())
    }

    pub fn yes(&self, key: &str) -> bool {
        self.get(key).is_some_and(|v| v.eq_ignore_ascii_case("T") || v.eq_ignore_ascii_case("TRUE"))
    }

    /// A length with its unit, as `10mil`.
    pub fn length(&self, key: &str) -> Option<Nm> {
        let v = self.get(key)?.trim();
        let digits = v.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '"');
        let value: f64 = digits.trim().replace(',', ".").parse().ok()?;
        let units = match v[digits.len()..].trim().to_ascii_lowercase().as_str() {
            "mm" => value / 25.4 * 10_000_000.0,
            "in" | "\"" => value * 10_000_000.0,
            // Without a unit it is one too.
            _ => value * 10_000.0,
        };
        value.is_finite().then(|| nm(units))
    }
}

pub fn latin(bytes: &[u8]) -> String {
    bytes.iter().map(|b| windows_letter(*b)).collect()
}

/// Letters of Windows' Western code page, which Altium writes where it does not say more.
pub fn windows_letter(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
        'ž', 'Ÿ',
    ];
    match b {
        0x80..=0x9f => HIGH[b as usize - 0x80],
        _ => b as char,
    }
}

/// Altium counts in 1/10000 mil. Ours are whole nanometres, rounded to 10 so that metric sizes come
/// out as they were typed.
pub fn nm(units: f64) -> Nm {
    // The range of our coordinates, with a little room to add widths.
    const LIMIT: f64 = 2_100_000_000.0;
    let v = (units * 2.54 / 10.0).round() * 10.0;
    if v.is_nan() { 0 } else { v.clamp(-LIMIT, LIMIT) as Nm }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_records() {
        let p = Props::parse(b"|RECORD=1|Name=A\xff\xe9|X=10.5mil|W=1,5mm|B=TRUE|EMPTY=|N=3\0");
        assert_eq!(p.text("NAME"), "A é");
        assert_eq!(p.length("X"), Some(266_700));
        assert_eq!(p.length("W"), Some(1_500_000));
        assert!(p.yes("B"));
        assert_eq!(p.get("EMPTY"), Some(""));
        assert_eq!(p.int("N"), Some(3));
        assert_eq!(p.int("RECORD"), Some(1));
    }

    #[test]
    fn prefers_what_holds_all_letters() {
        let p = Props::parse("|%UTF8%T=µΩ|T=??|UNICODE=EXISTS|UNICODE__N=937,49|N=?1".as_bytes());
        assert_eq!(p.text("T"), "µΩ");
        assert_eq!(p.text("N"), "Ω1");
    }

    #[test]
    fn metric_sizes_are_round() {
        assert_eq!(nm(393_701.0), 1_000_000);
        assert_eq!(nm(1e30), 2_100_000_000);
    }
}
