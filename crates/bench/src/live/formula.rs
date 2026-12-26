//! Formulas of what chips give, as they stand in `gains.txt`.

/// A part of a formula.
#[derive(Clone, PartialEq, Debug)]
pub enum Bit {
    Text(String),
    /// The voltage at a pin.
    Pin(usize),
    /// The current out of a pin.
    Amps(usize),
    /// The current through one of its meters.
    Meter(usize),
    /// What it feels.
    Feel,
    /// The whole supply.
    High,
}

/// Where the parts of a formula are.
pub struct Places<'a> {
    /// What the name of the chip says, by the letters for it.
    pub by: &'a [(char, f64)],
    pub is_used: &'a dyn Fn(usize) -> bool,
    pub pin: &'a dyn Fn(&str) -> Option<usize>,
    /// Meters that lead nowhere aren't there.
    pub meter: &'a dyn Fn(&str) -> Option<usize>,
}

/// Reads a formula, which `gains.txt` tells how to write. None if the chip has no such pin.
pub fn read(text: &str, at: &Places) -> Option<Vec<Bit>> {
    let mut all = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find(['[', '{']) {
        let (before, own) = rest.split_at(start);
        let end = own.find(if own.starts_with('[') { ']' } else { '}' })?;
        let name = &own[1..end];
        rest = &own[end + 1..];
        if own.starts_with('{') {
            all.push(Bit::Text(before.to_owned()));
            let letter = name.chars().next()?;
            let told = at.by.iter().find(|b| b.0 == letter);
            all.push(match (told, letter) {
                (Some((_, number)), _) => Bit::Text(format!("({number:e})")),
                (_, 'T') => Bit::Feel,
                (_, 'H') => Bit::High,
                _ => (at.meter)(name).map_or(Bit::Text("0".to_owned()), Bit::Meter),
            });
            continue;
        }
        if let Some(before) = before.strip_suffix('i') {
            all.extend([Bit::Text(before.to_owned()), Bit::Amps((at.pin)(name)?)]);
            continue;
        }
        all.push(Bit::Text(before.to_owned()));
        let (name, or) = name.split_once('=').map_or((name, None), |(name, or)| (name, Some(or)));
        match ((at.pin)(name), or) {
            (Some(p), None) => all.push(Bit::Pin(p)),
            (Some(p), Some(_)) if (at.is_used)(p) => all.push(Bit::Pin(p)),
            (_, Some(or)) => {
                all.push(Bit::Text("(".to_owned()));
                all.extend(read(if or == "mid" { "{H}/2" } else { or }, at)?);
                all.push(Bit::Text(")".to_owned()));
            }
            (None, None) => return None,
        }
    }
    all.push(Bit::Text(rest.to_owned()));
    all.retain(|b| !matches!(b, Bit::Text(t) if t.is_empty()));
    Some(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_find_their_places() {
        let pin = |name: &str| ["+", "-", "REF"].iter().position(|p| *p == name);
        let of = |text| {
            read(
                text,
                &Places {
                    by: &[('K', 50.0)],
                    is_used: &|p| p != 2,
                    pin: &pin,
                    meter: &|_| Some(0),
                },
            )
        };
        let text = |t: &str| Bit::Text(t.to_owned());
        assert_eq!(
            of("{K}*([+]-[-])+[REF=1.5]").unwrap(),
            [
                text("(5e1)"),
                text("*("),
                Bit::Pin(0),
                text("-"),
                Bit::Pin(1),
                text(")+"),
                text("("),
                text("1.5"),
                text(")")
            ]
        );
        assert_eq!(of("2*i[+]-{a}").unwrap(), [text("2*"), Bit::Amps(0), text("-"), Bit::Meter(0)]);
        assert_eq!(of("[OTHER=mid]").unwrap(), [text("("), Bit::High, text("/2"), text(")")]);
        assert_eq!(of("[OTHER]"), None);
    }
}
