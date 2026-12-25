//! Finds a model for simple parts by their value alone: `R1` with `4k7` is a resistor.

use crate::fields::{DEVICE, Fields, LIBRARY, NAME, PARAMS, PINS, SUBTYPE, quote};

const MICRO: [char; 5] = ['µ', 'μ', '𝛍', '𝜇', '𝝁'];
const OHM: [char; 5] = ['Ω', '\u{2126}', '𝛀', '𝛺', '𝝮'];

/// Fills in what a resistor, capacitor, inductor or source does not say about its model.
/// `prefix` is the reference without its number, `pins` has the numbers of the pins in order.
pub(crate) fn infer(fields: &mut Fields, prefix: &str, pins: &[String]) {
    let [first, second] = pins else { return };
    let get = |name: &str| fields.get(name).to_owned();
    let (device, subtype, params, value) = (get(DEVICE), get(SUBTYPE), get(PARAMS), get("Value"));
    let bare = device.is_empty()
        && subtype.is_empty()
        && !value.is_empty()
        && fields.get(LIBRARY).is_empty()
        && fields.get(NAME).is_empty();
    let letter = match bare {
        true => prefix.get(..1).unwrap_or(""),
        false => &device,
    };
    match letter {
        "R" | "L" | "C" if subtype.is_empty() => {
            if params.is_empty() {
                let (number, is_plain) = match part_value(&value, letter == "C") {
                    Read::Number(number) => (number, true),
                    Read::Formula => (value, false),
                    Read::Nothing => return,
                };
                let number = quoted(&number);
                fields.set(PARAMS, format!("{}={number}", letter.to_lowercase()));
                if !is_plain {
                    fields.set(SUBTYPE, "=".to_owned());
                }
            }
        }
        "V" | "I" if matches!(subtype.as_str(), "" | "DC") => {
            if !value.is_empty() {
                let (name, value) = match (value.strip_prefix("DC "), value.strip_prefix("AC ")) {
                    (Some(value), _) => ("dc", value),
                    (_, Some(value)) => ("ac", value),
                    _ => ("dc", value.as_str()),
                };
                let number = match part_value(value, false) {
                    Read::Number(number) => number,
                    Read::Formula => value.to_owned(),
                    Read::Nothing => return,
                };
                // What the parameters say themselves comes later and counts.
                fields.set(PARAMS, format!("{name}={} {params}", quoted(&number)));
            }
            fields.set(SUBTYPE, "DC".to_owned());
        }
        _ => return,
    }
    let letter = letter.to_owned();
    fields.set(DEVICE, letter);
    if fields.get(PINS).is_empty() {
        fields.set(PINS, format!("{first}=+ {second}=-"));
    }
}

/// Always with quotes, as an empty value would not be read without.
fn quoted(value: &str) -> String {
    let text = quote(value);
    if text.starts_with('"') { text } else { format!("\"{text}\"") }
}

enum Read {
    /// A number with a prefix, as fields have it.
    Number(String),
    Formula,
    /// A number that makes no sense, such as `1.2.3`.
    Nothing,
}

/// Reads a value as people write it on parts: `10k`, `4k7`, `100 nF`, `3,300uF`, `0R33`, `5V`.
fn part_value(text: &str, is_capacitor: bool) -> Read {
    let is_number = |c: char| c.is_ascii_digit() || matches!(c, ',' | '.' | ' ');
    let end = text.find(|c| !is_number(c)).unwrap_or(text.len());
    let (mantissa, mut rest) = text.split_at(end);
    if !mantissa.contains(|c: char| c.is_ascii_digit()) {
        return Read::Formula;
    }
    let mut prefix = String::new();
    let mut chars = rest.chars();
    if rest.get(..3).is_some_and(|r| r.starts_with('M') && r.eq_ignore_ascii_case("meg")) {
        prefix.push('M');
        rest = &rest[3..];
    } else if let Some(c) = chars.next().filter(|_| !(is_capacitor && rest == "F")) {
        if MICRO.contains(&c) {
            prefix.push('u');
            rest = chars.as_str();
        } else if "fFpPnNuUmMkKgGtT".contains(c) {
            // Nobody has peta-ohms or -farads.
            prefix.push(if "FPNU".contains(c) { c.to_ascii_lowercase() } else { c });
            rest = chars.as_str();
        }
    }
    let unit = |text: &str| -> usize {
        match text.chars().next() {
            Some(c) if "fFhHrRvVaA".contains(c) || OHM.contains(&c) => c.len_utf8(),
            _ if text.starts_with("ohm") => 3,
            _ => 0,
        }
    };
    rest = rest.trim_start();
    rest = &rest[unit(rest)..];
    let end = rest.find(|c: char| !c.is_ascii_digit() && c != ' ').unwrap_or(rest.len());
    let (part, rest) = rest.split_at(end);
    let part = part.trim();
    if unit(rest) != rest.len() || part.contains(' ') {
        return Read::Formula;
    }
    match without_thousands(mantissa) {
        Some(whole) if part.is_empty() || whole.contains('.') => {
            Read::Number(format!("{whole}{prefix}"))
        }
        Some(whole) => Read::Number(format!("{whole}.{part}{prefix}")),
        None => Read::Nothing,
    }
}

/// Leaves only a point before the decimals. `1,500` is 1500 and `1,5` is 1.5, since a separator
/// before three digits can stand for thousands. If nothing else tells, a comma does.
fn without_thousands(text: &str) -> Option<String> {
    let text: String = text.split(' ').collect();
    let other = |c: char| if c == '.' { ',' } else { '.' };
    let marks: Vec<(usize, char)> =
        text.match_indices([',', '.']).map(|(i, m)| (i, m.chars().next().unwrap_or('.'))).collect();
    let digits_after = |k: usize| {
        let end = marks.get(k + 1).map_or(text.len(), |m| m.0);
        end - marks[k].0 - 1
    };
    let decimal =
        match marks[..] {
            [] => '.',
            // Two marks of a kind can only be thousands, two different ones come in this order.
            [.., (_, before), (_, last)] if digits_after(marks.len() - 1) == 3 => {
                if before == last { other(last) } else { last }
            }
            [(1, only)] if text.starts_with('0') => only,
            [.., (_, last)] if digits_after(marks.len() - 1) != 3 => last,
            _ => '.',
        };
    for (k, &(_, mark)) in marks.iter().enumerate() {
        let is_last = k + 1 == marks.len();
        if mark == decimal && !is_last || mark != decimal && digits_after(k) != 3 {
            return None;
        }
    }
    Some(text.replace(other(decimal), "").replace(decimal, "."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_values() {
        for (text, wanted) in [
            ("10k", "10k"),
            ("4k7", "4.7k"),
            ("0R33", "0.33"),
            ("100 nF", "100n"),
            ("10 kΩ", "10k"),
            ("1k ohm", "1k"),
            ("3,300uF", "3300u"),
            ("3,3u", "3.3u"),
            ("0,100", "0.100"),
            ("1.234,5", "1234.5"),
            ("1,234,567", "1234567"),
            ("2.2µ", "2.2u"),
            ("1Meg", "1M"),
            ("100P", "100p"),
            ("1.5", "1.5"),
        ] {
            match part_value(text, true) {
                Read::Number(number) => assert_eq!(number, wanted, "{text}"),
                _ => panic!("{text}"),
            }
        }
        assert!(matches!(part_value("1F", true), Read::Number(n) if n == "1"));
        assert!(matches!(part_value("{r}", true), Read::Formula));
        assert!(matches!(part_value("V(a)*2", true), Read::Formula));
        assert!(matches!(part_value("1.2.3", true), Read::Nothing));
    }

    #[test]
    fn finds_models() {
        let pins = ["1", "2"].map(String::from);
        let read = |prefix: &str, value: &str| {
            let mut fields = Fields(vec![("Value".to_owned(), value.to_owned())]);
            infer(&mut fields, prefix, &pins);
            [DEVICE, SUBTYPE, PARAMS, PINS].map(|name| fields.get(name).to_owned())
        };
        assert_eq!(read("R", "4k7"), ["R", "", "r=\"4.7k\"", "1=+ 2=-"]);
        assert_eq!(read("C", "c0*2"), ["C", "=", "c=\"c0*2\"", "1=+ 2=-"]);
        assert_eq!(read("V", "AC 1"), ["V", "DC", "ac=\"1\" ", "1=+ 2=-"]);
        assert_eq!(read("D", "1N4148"), ["", "", "", ""]);
    }
}
