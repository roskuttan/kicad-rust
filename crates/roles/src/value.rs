//! Reads the values of parts, such as `4u7`, `0.1uF 10V` or `2k2`.

/// The number at the start of a value, with its prefix. `4u7` and `4.7uF` are the same.
pub fn number(value: &str) -> Option<f64> {
    let text: Vec<char> = value.trim_start().replace(',', ".").chars().collect();
    let digits = |from: usize| text[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut end = digits(0);
    if end == 0 && text.first() != Some(&'.') {
        return None;
    }
    if text.get(end) == Some(&'.') {
        end += 1 + digits(end + 1);
    }
    let whole: String = text[..end].iter().collect();
    let mut number: f64 = whole.parse().ok()?;
    while text.get(end) == Some(&' ') {
        end += 1;
    }
    let scale = text.get(end).and_then(|c| prefix(*c));
    if let Some(scale) = scale {
        // `4u7`, but not `0.1u 10V`.
        let after = digits(end + 1);
        if after > 0 && !whole.contains('.') {
            let part: String = text[end + 1..end + 1 + after].iter().collect();
            number += part.parse::<f64>().ok()? / 10f64.powi(after as i32);
        }
        number *= scale;
    }
    Some(number)
}

/// The value of a part, also if it is only one word of a longer name, such as in `R0402_4K7_1%` or
/// `C_100n_0402`.
pub fn of(kind: crate::Kind, text: &str) -> Option<f64> {
    use crate::Kind::{Capacitor, Ferrite, Inductor, Resistor};
    let whole = number(text);
    if whole.is_some() || !matches!(kind, Capacitor | Inductor | Resistor | Ferrite) {
        return whole;
    }
    let is_value = |word: &&str| {
        let word = word.replace(['µ', 'μ'], "u").to_ascii_lowercase();
        let from = word.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.' || c == ',');
        let mut rest = from.chars();
        let fits = from.len() < word.len()
            && rest.next().is_some_and(|c| match kind {
                Capacitor => "pnum".contains(c),
                Inductor => "num".contains(c),
                _ => "rkmg".contains(c),
            });
        let rest = rest.as_str().trim_start_matches(|c: char| c.is_ascii_digit());
        fits && matches!(rest, "" | "f" | "h" | "ohm" | "ohms" | "r")
    };
    number(text.split(['_', ' ', '-', '/']).find(is_value)?)
}

fn prefix(c: char) -> Option<f64> {
    Some(match c {
        'f' => 1e-15,
        'p' | 'P' => 1e-12,
        'n' | 'N' => 1e-9,
        'u' | 'µ' | 'μ' | 'U' => 1e-6,
        'm' => 1e-3,
        'R' | 'r' => 1.0,
        'k' | 'K' => 1e3,
        'M' => 1e6,
        'G' => 1e9,
        _ => return None,
    })
}

/// The capacitance in farads. Old drawings leave out the unit: `100n`, or only `22p`.
pub fn farads(value: &str) -> Option<f64> {
    number(value).filter(|v| (1e-14..1.0).contains(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_values_in_names() {
        use crate::Kind::{Capacitor, Resistor};
        let is = |kind, text: &str, v: f64| {
            let n = of(kind, text).unwrap();
            assert!((n - v).abs() <= v * 1e-9, "{text}: {n}");
        };
        is(Capacitor, "CC0402_100NF_16V_10%_X7R", 1e-7);
        is(Capacitor, "CTEB_2.2UF_35V_10%_254-500X840", 2.2e-6);
        is(Capacitor, "C_4u7_25V_0402", 4.7e-6);
        is(Resistor, "R0402_4R7_1%_0.0625W_200PPM", 4.7);
        is(Resistor, "R0402_100R_1%_0.0625W_100PPM", 100.0);
        is(Resistor, "R_0R_22.4A_0603", 0.0);
        is(Resistor, "R_49k9_0402", 49_900.0);
        assert_eq!(of(Resistor, "R_0402"), None);
        assert_eq!(of(Capacitor, "DNP"), None);
    }

    #[test]
    fn reads_values() {
        let is = |text: &str, v: f64| {
            let n = number(text).unwrap();
            assert!((n - v).abs() <= v * 1e-9, "{text}: {n}");
        };
        is("4u7", 4.7e-6);
        is("0.1uF 10V", 1e-7);
        is("100 nF", 1e-7);
        is("22uF/25V", 22e-6);
        is("2k2", 2200.0);
        is("5,1K", 5100.0);
        is("470", 470.0);
        is("0R", 0.0);
        is("6800pF", 6.8e-9);
        is("100NF_16V", 1e-7);
        assert_eq!(number("DNP"), None);
        assert_eq!(farads("0"), None);
    }
}
