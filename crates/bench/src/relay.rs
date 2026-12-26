//! Relays: which pins are the coil and the contacts, what the coil is made for, and how it rests.

use crate::view::View;
use ecad_roles::PadRef;
use std::sync::LazyLock;

const TABLE: &str = include_str!("relays.txt");

/// What a coil takes, if its name says nothing, in watts.
const WATTS: f64 = 0.36;

/// For what coils are made, in volts.
const USUAL: [f64; 13] = [1.5, 3.0, 4.5, 5.0, 6.0, 9.0, 12.0, 18.0, 24.0, 36.0, 48.0, 60.0, 110.0];

struct Family {
    names: Vec<&'static str>,
    watts: f64,
    coil: Vec<&'static str>,
    turns: bool,
    /// None: by their numbers.
    contacts: Option<Vec<[&'static str; 3]>>,
}

struct Table {
    families: Vec<Family>,
    volts: Vec<(&'static str, f64)>,
}

static ALL: LazyLock<Table> = LazyLock::new(|| {
    let mut table = Table { families: Vec::new(), volts: Vec::new() };
    let lines = TABLE.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty());
    for line in lines {
        if let Some((name, volts)) = line.split_once(" = ") {
            table.volts.push((name, volts.parse().expect("a voltage")));
            continue;
        }
        let words: Vec<Vec<&str>> =
            line.split('|').map(|f| f.split_whitespace().collect()).collect();
        let [names, watts, coil, contacts] = &words[..] else { panic!("{line}") };
        let of_contact = |text: &&'static str| {
            let ends: Vec<_> = text.split('/').collect();
            <[&str; 3]>::try_from(ends).unwrap_or_else(|_| panic!("{line}"))
        };
        table.families.push(Family {
            names: names.clone(),
            watts: watts[0].parse().expect("watts"),
            coil: coil.iter().copied().filter(|w| *w != "turns").collect(),
            turns: coil.contains(&"turns"),
            contacts: (contacts[0] != "by").then(|| contacts.iter().map(of_contact).collect()),
        });
    }
    table
});

/// How a relay comes back to rest.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Rest {
    /// By itself, as soon as its coil is off.
    Falls,
    /// It stays. The other direction of the current brings it back.
    Turns,
    /// It stays. A second coil brings it back.
    Second,
}

pub struct Relay {
    /// The second one brings it back.
    pub coils: Vec<[PadRef; 2]>,
    pub rest: Rest,
    pub volts: f64,
    pub watts: f64,
    /// Whether its name tells the voltage.
    pub is_told: bool,
    /// Whether its kind is known.
    pub is_known: bool,
    /// The middle, what it is joined to at rest, and what else.
    pub contacts: Vec<[Option<PadRef>; 3]>,
}

impl Relay {
    pub fn ohms(&self) -> f64 {
        self.volts * self.volts / self.watts
    }
}

/// The rest of a name behind that of a family, from its first free digit on.
fn find<'t>(names: &'t str, name: &str) -> Option<&'t str> {
    let bytes = names.as_bytes();
    let fits = |at: usize| {
        let is_edge = at == 0 || !bytes[at - 1].is_ascii_alphanumeric() && bytes[at - 1] != b'.';
        let is_same = |(w, n): (&u8, u8)| *w == n || n == b'#' && w.is_ascii_digit();
        is_edge
            && bytes.len() >= at + name.len()
            && bytes[at..].iter().zip(name.bytes()).all(is_same)
    };
    (0..bytes.len())
        .find(|&at| names.is_char_boundary(at) && fits(at))
        .and_then(|at| names.get(at + name.find('#').unwrap_or(name.len())..))
}

/// The voltage in a name: `12VDC`, `DC5`, or a usual one behind the name of a family, as in
/// `JQC-3FF-005-1Z`.
fn volts(names: &str, after: Option<&str>) -> Option<f64> {
    let coded = ALL.volts.iter().find(|(name, _)| find(names, name).is_some());
    if let Some((_, volts)) = coded {
        return Some(*volts);
    }
    // Numbers with what is around them.
    let numbers = |text: &str| -> Vec<(f64, bool)> {
        let bytes = text.as_bytes();
        let is_part = |b: &u8| b.is_ascii_digit() || *b == b'.';
        let (mut all, mut i) = (Vec::new(), 0);
        while i < bytes.len() {
            if !bytes[i].is_ascii_digit() {
                i += 1;
                continue;
            }
            let end = i + bytes[i..].iter().take_while(|b| is_part(b)).count();
            let is_volts = bytes.get(end) == Some(&b'V') || bytes[..i].ends_with(b"DC");
            let run = text[i..end].trim_end_matches('.');
            match run.parse::<f64>() {
                Ok(number) => all.push((number, is_volts)),
                Err(_) => all.extend(run.split('.').filter_map(|n| Some((n.parse().ok()?, false)))),
            }
            i = end;
        }
        all
    };
    let is_usual = |v: &f64| USUAL.contains(v);
    let marked = numbers(names).into_iter().find(|n| n.1 && is_usual(&n.0));
    if let Some((volts, _)) = marked {
        return Some(volts);
    }
    let own = numbers(after?);
    let whole = own.iter().map(|n| n.0).find(is_usual);
    // Its last digits, as in `RT314012` and `SRD-S-112D`.
    let ends = || {
        let long = own.iter().map(|n| n.0).filter(|n| *n >= 100.0);
        long.flat_map(|n| [n % 1000.0, n % 100.0]).find(is_usual)
    };
    whole.or_else(ends)
}

pub fn of(view: &View, part: u32) -> Option<Relay> {
    let names = view.names(part);
    let pads = view.by_number(part);
    let pad = |name: &str| {
        let by_number = |r: &&PadRef| view.roles.pad(**r).number == name;
        let by_name = |r: &&PadRef| view.pin(**r) == name;
        pads.iter().find(by_number).or_else(|| pads.iter().find(by_name)).copied()
    };
    let coils = |names: &[&str]| -> Option<Vec<[PadRef; 2]>> {
        names.chunks(2).map(|c| Some([pad(c[0])?, pad(c.get(1)?)?])).collect()
    };
    let own = ALL.families.iter().filter_map(|f| {
        let fits = f.names.iter().filter_map(|n| Some((n.len(), find(&names, n)?)));
        let (long, after) = fits.max_by_key(|n| n.0)?;
        Some((long, after, f))
    });
    let mut own: Vec<_> = own.collect();
    own.sort_by_key(|o| std::cmp::Reverse(o.0));
    let family = own.into_iter().find_map(|(_, after, f)| Some((after, f, coils(&f.coil)?)));

    let has = |word: &str| names.contains(word);
    let (after, watts, coils, turns, listed) = match family {
        Some((after, f, coils)) => (Some(after), f.watts, coils, f.turns, f.contacts.as_ref()),
        None => {
            let mut own = coils(&["A1", "A2"])?;
            own.extend(coils(&["B1", "B2"]).into_iter().flatten());
            (None, WATTS, own, has("LATCHING_1COIL"), None)
        }
    };
    let contacts: Vec<_> = match listed {
        Some(all) => all.iter().map(|c| c.map(pad)).collect(),
        None => (1..=4)
            .filter_map(|n| {
                let one = |k: &str| pad(&format!("{n}{k}")).or_else(|| pad(&format!("{n}{k}A")));
                let [middle, closed, third, fourth] = ["1", "2", "3", "4"].map(one);
                match middle {
                    Some(_) => Some([middle, closed, fourth.or(third)]),
                    None => third.filter(|_| fourth.is_some()).map(|_| [third, None, fourth]),
                }
            })
            .collect(),
    };
    let rest = match coils.len() {
        2.. => Rest::Second,
        _ if turns => Rest::Turns,
        _ => Rest::Falls,
    };
    let told = volts(&names, after);
    // Without it, what its coil hangs on.
    let hangs = || {
        let of = |r: &PadRef| view.intent.net(view.net(*r)).volts;
        coils.iter().flatten().filter_map(of).filter(|v| *v > 1.0).reduce(f64::max)
    };
    Some(Relay {
        volts: told.or_else(hangs).unwrap_or(5.0),
        is_told: told.is_some(),
        is_known: after.is_some(),
        watts,
        coils,
        rest,
        contacts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_tell_the_voltage() {
        let of = |name: &str, family: &str| volts(name, find(name, family));
        assert_eq!(of("SRD-12VDC-SL-C", "SRD"), Some(12.0));
        assert_eq!(of("JQC-3FF-005-1Z", "JQC-3FF"), Some(5.0));
        assert_eq!(of("G5LE-1 DC24", "G5LE"), Some(24.0));
        assert_eq!(of("EC2-4.5NU", "EC2"), Some(4.5));
        assert_eq!(of("EE2-12SNUH", "EE2-##SNU"), Some(12.0));
        assert_eq!(of("RT314012", "RT3"), Some(12.0));
        assert_eq!(of("SRD-S-105D", "SRD"), Some(5.0));
        assert_eq!(of("40.31.7.024.0000", "40.31"), Some(24.0));
        assert_eq!(of("IM06", "IM0"), Some(12.0));
        assert_eq!(of("RELAY_SPDT OMRON-G5LE-1", "G5LE"), None);
    }
}
