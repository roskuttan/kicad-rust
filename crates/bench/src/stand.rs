//! Finds a model for every part except regulators: from its value, or one that stands in for it.

use crate::element::{Curve, Does, Element, End};
use crate::known::{self, ChipKind};
use crate::relay;
use crate::triangle;
use crate::view::{LAMP_MINUS, LAMP_PLUS, SUPPLY_PINS, View, is_called, is_supply_pin};
use crate::{Grade, Stand};
use ecad_board::NetId;
use ecad_roles::value::{farads, number};
use ecad_roles::{Kind, NetKind, PadRef};

pub(crate) fn has(text: &str, words: &[&str]) -> bool {
    words.iter().any(|w| text.contains(w))
}

/// The words of a value that may hold a number. Sizes such as `0603` only count if nothing else does.
fn numbers(value: &str) -> impl Iterator<Item = &str> {
    let is_size = |w: &&str| {
        matches!(*w, "0201" | "0402" | "0603" | "0805" | "1206" | "1210" | "1812" | "2010" | "2512")
    };
    let words = || value.split([' ', '/', '_', ',', ';']).filter(|w| !w.is_empty());
    words().filter(move |w| !is_size(w)).chain(words().filter(is_size))
}

/// A resistance such as `4k7`, `9x1K`, `NTC 10k`, `R010`, `R1206_10K_1%` or `120 Ohm`.
pub fn ohms(value: &str) -> Option<f64> {
    let plain = numbers(value).find_map(|word| {
        // Several in one part.
        let word = match word.split_once(['x', 'X']) {
            Some((n, each)) if n.parse::<u32>().is_ok() => each,
            _ => word,
        };
        number(word).filter(|v| (0.0..=1e11).contains(v) && !word.ends_with('%'))
    });
    plain.or_else(|| {
        numbers(value).find_map(|word| {
            let part = word.strip_prefix(['R', 'r'])?;
            let is_whole = !part.is_empty() && part.chars().all(|c| c.is_ascii_digit());
            is_whole.then(|| format!("0.{part}").parse().ok())?
        })
    })
}

/// The voltage in a value: `5V1`, `BZX84C12`, `3.3V`.
fn zener_volts(text: &str) -> Option<f64> {
    /// The usual series, from 1N4728 on.
    const SERIES: [f64; 37] = [
        3.3, 3.6, 3.9, 4.3, 4.7, 5.1, 5.6, 6.2, 6.8, 7.5, 8.2, 9.1, 10.0, 11.0, 12.0, 13.0, 15.0,
        16.0, 18.0, 20.0, 22.0, 24.0, 27.0, 30.0, 33.0, 36.0, 39.0, 43.0, 47.0, 51.0, 56.0, 62.0,
        68.0, 75.0, 82.0, 91.0, 100.0,
    ];
    /// From 1N5221 on, also as MMSZ5221.
    const OTHER: [f64; 32] = [
        2.4, 2.5, 2.7, 2.8, 3.0, 3.3, 3.6, 3.9, 4.3, 4.7, 5.1, 5.6, 6.0, 6.2, 6.8, 7.5, 8.2, 8.7,
        9.1, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 17.0, 18.0, 19.0, 20.0, 22.0, 24.0,
    ];
    let coded = |start: &str, first: usize, list: &[f64]| {
        let at = text.find(start)? + start.len() - 2;
        let code: usize = text.get(at..at + 4)?.parse().ok()?;
        list.get(code.checked_sub(first)?).copied()
    };
    let by_code = coded("1N47", 4728, &SERIES)
        .or_else(|| coded("1N52", 5221, &OTHER))
        .or_else(|| coded("MMSZ52", 5221, &OTHER));
    // `BZT52B15`, `BZX84-C5V1`, `MMSZ15T1G`, `MM3Z4V7`.
    let by_name = || {
        let mut words = text.split_whitespace();
        words.find_map(|word| {
            let rest = match word.strip_prefix("BZ") {
                Some(rest) => rest.get(1..)?.split_once(['B', 'C'])?.1,
                None => ["MMSZ", "MM3Z", "MM5Z"].iter().find_map(|p| word.strip_prefix(p))?,
            };
            let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
            let whole = digits(rest);
            if !(1..=2).contains(&whole) {
                return None;
            }
            let part = rest[whole..].strip_prefix('V').map_or("", |part| &part[..digits(part)]);
            format!("{}.{part}", &rest[..whole]).trim_end_matches('.').parse::<f64>().ok()
        })
    };
    by_code
        .or_else(by_name)
        .or_else(|| {
            // `5V1`, `C5V1`, `12V`, `B12`.
            let bytes: Vec<char> = text.chars().collect();
            let digits =
                |from: usize| bytes[from..].iter().take_while(|c| c.is_ascii_digit()).count();
            (0..bytes.len()).filter(|&i| i == 0 || !bytes[i - 1].is_ascii_digit()).find_map(|i| {
                let whole = digits(i);
                let end = i + whole;
                if whole == 0 || whole > 3 || !matches!(bytes.get(end), Some('V' | '.')) {
                    return None;
                }
                let part = digits(end + 1);
                let text: String = bytes[i..end]
                    .iter()
                    .chain(['.'].iter())
                    .chain(bytes[end + 1..end + 1 + part].iter())
                    .collect();
                text.trim_end_matches('.').parse::<f64>().ok()
            })
        })
        .filter(|v| (1.8..=200.0).contains(v))
}

const SCHOTTKY: [&str; 17] = [
    "SCHOTTKY", "BAT", "MBR", "PMEG", "1N58", "STPS", "NSR", "SS1", "SS2", "SS3", "SS5", "SK3",
    "SK5", "RB5", "B58", "DB2", "SB1",
];
const ZENER: [&str; 11] =
    ["ZENER", "BZX", "BZT", "BZV", "MMSZ", "1N47", "1N52", "MM3Z", "MM5Z", "UDZ", "TZM"];

fn is_schottky(text: &str) -> bool {
    // `B540C`, `B0520W`.
    let is_b = text.split_whitespace().any(|w| {
        w.strip_prefix('B')
            .is_some_and(|r| r.chars().take(3).filter(char::is_ascii_digit).count() == 3)
    });
    is_b || has(text, &SCHOTTKY)
}

/// Whether a text tells how warm a white is, as `3000K`.
fn has_warmth(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric()).filter_map(|w| w.strip_suffix('K')).any(|w| {
        let digits = w.trim_start_matches(|c: char| c.is_ascii_alphabetic());
        digits.len() == 4 && digits.parse().is_ok_and(|n: u32| (1800..=7500).contains(&n))
    })
}

/// The voltage at 10 mA of a light of this colour, and whether the colour is known.
pub(crate) fn light(text: &str) -> (f64, bool) {
    let by = |words: &[&str]| {
        text.split(|c: char| !c.is_ascii_alphabetic()).any(|w| words.contains(&w))
            || words.iter().any(|w| w.len() > 3 && text.contains(w))
    };
    if by(&["INFRARED", "IR"]) {
        (1.3, true)
    } else if by(&["BLUE", "WHITE", "BLU", "WHT", "CW", "WW", "NW"]) || has_warmth(text) {
        (3.0, true)
    } else if by(&["GREEN", "GRN"]) {
        (2.4, true)
    } else if by(&["YELLOW", "ORANGE", "AMBER", "YEL"]) {
        (2.0, true)
    } else {
        (1.9, by(&["RED"]))
    }
}

const P_FIELD: [&str; 27] = [
    "P-CH", "P CH", "PMOS", "P-MOS", "PCH", "AO3401", "AO3407", "AO3413", "AO3415", "AO3423",
    "SI2301", "SI2305", "SI2307", "SI2323", "SI4435", "DMG2305", "DMP", "IRLML64", "IRLML93",
    "IRLML52", "BSS84", "FDN340", "FDN338", "IRF9", "IRF49", "IRF53", "TP0610",
];
const PNP: [&str; 29] = [
    "PNP", "BC556", "BC557", "BC558", "BC559", "BC807", "BC856", "BC857", "BC858", "BC859",
    "BC860", "BC327", "BC328", "BC307", "2N3906", "2N2907", "3906", "2907", "S8550", "MPSA92",
    "A92", "TIP32", "TIP42", "BD136", "BD138", "BD140", "S9012", "S9015", "2SA",
];

const N_FIELD: [&str; 22] = [
    "MOSFET", "NMOS", "N-MOS", "N-CH", "N CH", "NCH", "AO34", "AOD", "SI23", "2N700", "BSS138",
    "BSS123", "BS170", "DMN", "DMG", "IRLML", "IRLZ", "IRF", "FDN", "NTR", "CJ2302", "SQJ",
];
const NPN: [&str; 16] = [
    "NPN", "MMBT", "BC54", "BC81", "BC84", "BC33", "2N39", "2N22", "S8050", "SS8050", "S9013",
    "S9014", "TIP31", "TIP41", "BD13", "2SC",
];

/// The pins of a transistor without names in a package that nearly all makers use the same way.
fn usual_pins(about: &str, count: usize) -> &'static [(&'static str, &'static str)] {
    // Two with their drains joined, for the protection of a cell.
    if has(about, &["FS8205", "8205A", "8205S"]) {
        return match count {
            8 => &[("D", "1"), ("S1", "2"), ("G1", "4"), ("G2", "5"), ("S2", "6")],
            6 => &[("S1", "1"), ("D", "2"), ("S2", "3"), ("G2", "4"), ("G1", "6")],
            _ => &[],
        };
    }
    let is_small = has(about, &["SOT-23", "SOT23", "SC-70", "SC70", "SOT-323", "SOT323"]);
    let is_large = has(about, &["TO-220", "TO-252", "TO-263", "DPAK", "SOT-223", "TO-247"]);
    let is_field = has(about, &P_FIELD) || has(about, &N_FIELD);
    let is_bipolar = has(about, &PNP) || has(about, &NPN);
    match (is_field, is_bipolar) {
        (true, false) if is_small && count == 3 => &[("G", "1"), ("S", "2"), ("D", "3")],
        (true, false) if is_large && count <= 4 => &[("G", "1"), ("D", "2"), ("S", "3")],
        (false, true) if is_small && count == 3 => &[("B", "1"), ("E", "2"), ("C", "3")],
        (false, true) if is_large && count <= 4 => &[("B", "1"), ("C", "2"), ("E", "3")],
        _ => &[],
    }
}

/// Several resistors in one package that looks like a chip.
pub(crate) const RESISTORS: [&str; 4] =
    ["R_ARRAY", "R_NETWORK", "RESISTOR NETWORK", "RESISTOR ARRAY"];

const PUSHED: [&str; 19] = [
    "PUSH", "TACT", "KEY", "BUTTON", "BTN", "RESET", "RST", "BOOT", "KMR", "SKRK", "EVQ", "PTS",
    "B3F", "B3U", "434", "430", "FSM", "TS-1", "SKQ",
];
/// Those that stay where they are put.
const STAYS: [&str; 9] = [
    "SLID", "TOGGLE", "ROCKER", "SPDT", "DPDT", "DIP", "LATCH", "SWITCH_INV", "ONOFF",
];

/// Whether a switch is only closed while a finger is on it. If its name says nothing, one that a chip
/// or a pull-up looks at is, and one that power goes through is not.
pub(crate) fn is_pushed(v: &View, part: u32) -> bool {
    let about = v.about(part);
    if v.part_kind(part) == Kind::Jumper || has(&about, &STAYS) {
        return false;
    }
    let nets = v.by_net(part, |_| true);
    let is_read = |r: PadRef| {
        let all = v.on(v.net(r)).iter().filter(|p| p.part != part);
        let mut others = all.map(|p| (v.part_kind(p.part), is_supply_pin(&v.pin(*p)))).peekable();
        v.kind(r) == NetKind::Signal
            && others.peek().is_some()
            && others.all(|(kind, is_supply)| {
                matches!(kind, Kind::Chip | Kind::Resistor | Kind::Capacitor) && !is_supply
            })
    };
    has(&about, &PUSHED) || nets.len() == 2 && nets.iter().any(|n| is_read(n[0]))
}

/// Builds the elements of the parts.
pub(crate) struct Builder<'a> {
    pub view: View<'a>,
    pub elements: Vec<Element>,
    pub parts: Vec<Stand>,
    /// Regulators that are turned off, and what they would make.
    pub off: Vec<(u32, NetId)>,
}

impl Builder<'_> {
    pub fn add(&mut self, part: u32, does: Does, ends: impl Into<Vec<End>>) {
        self.elements.push(Element { part, does, ends: ends.into() });
    }

    pub fn join(&mut self, part: u32, a: PadRef, b: PadRef, ohms: f64) {
        self.add(part, Does::Resistor { ohms }, [End::Pad(a), End::Pad(b)]);
    }

    pub fn say(&mut self, part: u32, grade: Grade, says: impl Into<String>) {
        self.parts[part as usize] = Stand { grade, says: says.into() };
    }

    /// Everything but regulators and what chips take.
    pub fn plain(&mut self, part: u32) {
        let v = self.view;
        if v.is_absent(part) && !v.is_entry(part) {
            return self.say(part, Grade::Value, "not fitted");
        }
        let about = v.about(part);
        let value = v.footprint(part).value().to_owned();
        let pads = v.by_number(part);
        let is_switch = v.part(part).reference.to_uppercase().contains("SW");
        match v.part_kind(part) {
            Kind::Resistor => self.resistor(part, &value, &pads),
            Kind::Chip if has(&about, &RESISTORS) => self.resistor(part, &value, &pads),
            Kind::Capacitor => {
                let [a, b] = pads[..] else {
                    return self.say(part, Grade::Out, "a capacitor with other than two pins");
                };
                match farads(&value).or_else(|| numbers(&value).find_map(farads)) {
                    Some(farads) => {
                        self.add(part, Does::Capacitor { farads }, [End::Pad(a), End::Pad(b)]);
                    }
                    None => self.say(part, Grade::Out, "its value can't be read"),
                }
            }
            Kind::Inductor => {
                let henries = numbers(&value).filter_map(number).find(|v| (1e-10..1.0).contains(v));
                let known = henries.unwrap_or(1e-5);
                let ohms = 0.02 + (3000.0 * known).min(5.0);
                let mut done = Vec::new();
                for &a in &pads {
                    let Some(b) = v.roles.other_side(a) else { continue };
                    if !done.contains(&a) {
                        let does = Does::Coil { henries: known, ohms };
                        self.add(part, does, [End::Pad(a), End::Pad(b)]);
                        done.push(b);
                    }
                }
                self.say(part, Grade::Guess, format!("its wire taken as {ohms:.2} Ω"));
            }
            Kind::Ferrite | Kind::Fuse => {
                let rating = ecad_intent::fuse_amps(v.footprint(part));
                let ohms = match v.part(part).kind {
                    Kind::Fuse => (0.1 / rating.unwrap_or(2.0)).min(1.0),
                    _ => 0.03,
                };
                self.through(part, &pads, ohms);
                self.say(part, Grade::Guess, format!("taken as {ohms:.2} Ω"));
            }
            Kind::NetTie => self.through(part, &pads, 0.001),
            Kind::Jumper => self.jumper(part, &about, &pads),
            Kind::Switch => self.switch(part, &pads),
            Kind::Connector if is_switch => self.switch(part, &pads),
            Kind::Diode => self.diode(part, &about, &pads),
            Kind::Led => self.led(part, &about, &pads),
            Kind::Protection => {
                self.say(part, Grade::Value, "does nothing while the voltage is normal")
            }
            Kind::Transistor => self.transistor(part, &about),
            Kind::Crystal => {
                let has_supply = v.pads(part).any(|r| v.kind(r) == NetKind::Supply);
                if has_supply {
                    self.chip(part);
                }
            }
            Kind::Relay => self.relay(part),
            Kind::Transformer => {
                self.say(part, Grade::Out, "a transformer only passes on what changes");
            }
            _ => {}
        }
    }

    /// Joins the sides of a part, also of one with several lines.
    fn through(&mut self, part: u32, pads: &[PadRef], ohms: f64) {
        let mut done = Vec::new();
        for &a in pads {
            let Some(b) = self.view.roles.other_side(a) else { continue };
            if !done.contains(&a) {
                self.join(part, a, b, ohms);
                done.push(b);
            }
        }
    }

    fn resistor(&mut self, part: u32, value: &str, pads: &[PadRef]) {
        let v = self.view;
        // One to turn often has a label instead of a value.
        let turns = pads.iter().filter(|&&r| v.net(r) != NetId::NONE).count() == 3;
        let Some(ohms) = ohms(value).or(turns.then_some(1e4)) else {
            return self.say(part, Grade::Out, "its value can't be read");
        };
        let ohms = ohms.max(0.01);
        let common: Vec<PadRef> =
            pads.iter().copied().filter(|&r| is_called(&v.pin(r), &["COM", "COMMON"])).collect();
        match (pads, &common[..]) {
            (_, [common]) => {
                for &r in pads.iter().filter(|r| *r != common) {
                    self.join(part, *common, r, ohms);
                }
            }
            (&[a, wiper, b, ..], _) if pads.len() == 3 || turns => {
                self.join(part, a, wiper, ohms / 2.0);
                self.join(part, wiper, b, ohms / 2.0);
                self.say(part, Grade::Guess, "taken as turned to the middle");
            }
            _ => {
                self.through(part, pads, ohms);
                if pads.len() != 2 && pads.iter().all(|&r| v.roles.other_side(r).is_none()) {
                    self.say(part, Grade::Out, "which pins belong together isn't known");
                }
            }
        }
    }

    fn jumper(&mut self, part: u32, about: &str, pads: &[PadRef]) {
        let is_closed = has(about, &["BRIDGED", "CLOSED"]);
        match pads {
            [a, b] if is_closed => {
                self.join(part, *a, *b, 0.001);
                self.say(part, Grade::Value, "closed");
            }
            [a, b, _] if has(about, &["BRIDGED12", "BRIDGED 1-2", "PINS 1+2"]) => {
                self.join(part, *a, *b, 0.001);
                self.say(part, Grade::Value, "closed between 1 and 2");
            }
            [_, a, b] if has(about, &["BRIDGED23"]) => {
                self.join(part, *a, *b, 0.001);
                self.say(part, Grade::Value, "closed between 2 and 3");
            }
            _ if has(about, &["OPEN"]) => self.say(part, Grade::Value, "open"),
            _ => self.say(part, Grade::Guess, "taken as open"),
        }
    }

    fn switch(&mut self, part: u32, pads: &[PadRef]) {
        let v = self.view;
        if is_pushed(&v, part) {
            return self.say(part, Grade::Guess, "taken as not pressed");
        }
        // A switch that stays where it is put, in a supply, turns the board on.
        let nets = v.by_net(part, |r| v.kind(r) != NetKind::Ground);
        let is_supply = |r: PadRef| v.kind(r) == NetKind::Supply;
        if pads.len() >= 2
            && (nets.len() == 2 || nets.len() > 2 && nets.iter().any(|n| is_supply(n[0])))
        {
            self.join(part, nets[0][0], nets[1][0], 0.02);
            return self.say(part, Grade::Guess, "taken as switched on");
        }
        self.say(part, Grade::Guess, "taken as open");
    }

    /// The pads with this name, one for each net.
    fn called(&self, part: u32, words: &[&str]) -> Vec<PadRef> {
        let v = self.view;
        v.by_net(part, |r| is_called(&v.pin(r), words)).into_iter().map(|p| p[0]).collect()
    }

    /// Anodes with their cathodes.
    fn diodes(&self, part: u32, pads: &[PadRef]) -> Vec<(PadRef, PadRef)> {
        let anodes = self.called(part, &["A", "ANODE"]);
        let cathodes = self.called(part, &["K", "C", "CATHODE", "KATHODE"]);
        let nets = self.view.by_net(part, |_| true);
        match (&anodes[..], &cathodes[..]) {
            // Both ways, for surges.
            ([_, _], []) if nets.len() == 2 => Vec::new(),
            ([a], all) if !all.is_empty() => all.iter().map(|k| (*a, *k)).collect(),
            (all, [k]) if !all.is_empty() => all.iter().map(|a| (*a, *k)).collect(),
            // The band is at pin 1 in nearly all libraries.
            _ => match (pads, &nets[..]) {
                (&[a, b], _) => match (anodes.first(), cathodes.first()) {
                    (Some(&x), _) | (None, Some(&x)) if x == a => {
                        if anodes.is_empty() {
                            vec![(b, a)]
                        } else {
                            vec![(a, b)]
                        }
                    }
                    (Some(_), _) => vec![(b, a)],
                    (_, Some(_)) => vec![(a, b)],
                    _ => vec![(b, a)],
                },
                (_, [a, b]) => vec![(b[0], a[0])],
                _ => Vec::new(),
            },
        }
    }

    /// A reference of voltage that takes what is too much.
    fn shunt(&mut self, part: u32, own: known::Reference) {
        let one = |words: &[&str]| self.called(part, words).first().copied();
        let (k, a) = (one(&["K", "C", "CATHODE", "+REFF", "+"]), one(&["A", "ANODE", "-REFF", "-"]));
        let (Some(k), Some(a)) = (k, a) else {
            return self.say(part, Grade::Out, "which of its pins are K and A isn't known");
        };
        let seen = if own.way == known::Holds::Shunt { Some(k) } else { one(&["REF", "R", "FB", "ADJ"]) };
        let Some(seen) = seen else {
            return self.say(part, Grade::Out, "which of its pins is REF isn't known");
        };
        let is_upper = own.way == known::Holds::Upper;
        let does = Does::Shunt { volts: own.volts, least: own.drop, is_upper };
        self.add(part, does, [k, a, seen].map(End::Pad));
        self.say(part, Grade::Known, format!("holds {} V", own.volts));
    }

    fn diode(&mut self, part: u32, about: &str, pads: &[PadRef]) {
        let v = self.view;
        if let Some(own) = known::shunt(&v.names(part)) {
            return self.shunt(part, own);
        }
        let curve = if has(about, &ZENER) {
            match zener_volts(about) {
                Some(volts) => Curve::Zener(volts),
                None => return self.say(part, Grade::Out, "the voltage it holds isn't known"),
            }
        } else if is_schottky(about) {
            Curve::Schottky
        } else {
            Curve::Silicon
        };
        let is_named = v.footprint(part).value().chars().filter(char::is_ascii_digit).count() >= 2;
        let found = self.diodes(part, pads);
        for &(a, k) in &found {
            self.add(part, Does::Diode(curve), [End::Pad(a), End::Pad(k)]);
        }
        let grade = if is_named { Grade::Known } else { Grade::Guess };
        match (curve, found.is_empty()) {
            (_, true) => self.say(part, Grade::Out, "which way its diodes point isn't known"),
            (Curve::Zener(volts), _) => {
                self.say(part, Grade::Known, format!("a common diode that holds {volts} V"));
            }
            (Curve::Schottky, _) => self.say(part, grade, "a common Schottky diode"),
            _ => self.say(part, grade, "a common silicon diode"),
        }
    }

    fn led(&mut self, part: u32, about: &str, pads: &[PadRef]) {
        let v = self.view;
        let has_chip =
            v.pads(part).any(|r| is_called(&v.pin(r), &["VDD", "VCC", "DIN", "DI", "DO"]));
        if has_chip {
            return self.chip(part);
        }
        // Several colours, with one side in common.
        let mut found = Vec::new();
        for (colour, volts) in [("R", 1.9), ("G", 3.0), ("B", 3.0)] {
            let own = |side: &str| {
                self.called(part, &[&*format!("{colour}{side}"), &*format!("{side}{colour}")])
            };
            let (a, k) = (own("A"), own("K"));
            let common = |side: &str| self.called(part, &[side, "COM"]);
            let pair = match (a.first(), k.first()) {
                (Some(&a), Some(&k)) => Some((a, k)),
                (Some(&a), None) => common("K").first().map(|&k| (a, k)),
                (None, Some(&k)) => common("A").first().map(|&a| (a, k)),
                _ => None,
            };
            found.extend(pair.map(|(a, k)| (a, k, volts)));
        }
        let (volts, is_known) = light(about);
        if found.is_empty() {
            found = self.diodes(part, pads).into_iter().map(|(a, k)| (a, k, volts)).collect();
        }
        for &(a, k, volts) in &found {
            self.add(part, Does::Diode(Curve::Light(volts)), [End::Pad(a), End::Pad(k)]);
        }
        match found.len() {
            0 => self.say(part, Grade::Out, "which way it points isn't known"),
            1 if is_known => self.say(part, Grade::Known, format!("a light with {volts} V")),
            1 => self.say(part, Grade::Guess, "taken as red, with 1.9 V"),
            _ => self.say(part, Grade::Known, "lights with 1.9 to 3 V"),
        }
    }

    fn transistor(&mut self, part: u32, about: &str) {
        let v = self.view;
        // Two in one package have numbers behind the letters.
        let usual = usual_pins(about, v.by_number(part).len());
        let one = |letter: &str, n: &str| -> Option<PadRef> {
            let names = [format!("{letter}{n}"), format!("{n}{letter}")];
            let names = &names;
            let has_name = |r: PadRef| {
                let pin = v.pin(r);
                // `S_1`, `S_2` are several pins of one source.
                names.contains(&pin)
                    || n.is_empty() && pin.split('_').next() == Some(letter)
                    || !n.is_empty()
                        && letter == "D"
                        && matches!(&*pin, "D" | "D12" | "D1D2" | "D1/D2")
            };
            let is_usual = |r: PadRef| {
                let own = usual.iter().find(|u| *u.0 == *names[0]);
                let both = usual.iter().find(|u| letter == "D" && u.0 == "D");
                let number = own.or(both).map(|u| u.1);
                v.pin(r).is_empty() && number == Some(&*v.roles.pad(r).number)
            };
            v.pads(part).find(|&r| has_name(r)).or_else(|| v.pads(part).find(|&r| is_usual(r)))
        };
        let mut found = 0;
        let mut says = "";
        for n in ["", "1", "2"] {
            if let (Some(d), Some(g), Some(s)) = (one("D", n), one("G", n), one("S", n)) {
                let is_p = has(about, &P_FIELD);
                let is_small = has(about, &["2N700", "BSS138", "BS170", "BSS84", "BSS123"]);
                let is_large = has(about, &["IRF", "TO-220", "TO-247", "IRLZ", "STP"]);
                let (starts, ohms) = match (is_small, is_large) {
                    (true, _) => (1.6, 2.0),
                    (_, true) => (3.0, 0.03),
                    _ => (1.2, 0.04),
                };
                let does = Does::Field { is_n: !is_p, starts, ohms };
                self.add(part, does, [d, g, s].map(End::Pad));
                says = if is_p {
                    "a common P-channel transistor"
                } else {
                    "a common N-channel transistor"
                };
                found += 1;
            } else if let (Some(c), Some(b), Some(e)) = (one("C", n), one("B", n), one("E", n)) {
                let is_npn = !has(about, &PNP);
                self.add(part, Does::Bipolar { is_npn }, [c, b, e].map(End::Pad));
                says = if is_npn { "a common NPN transistor" } else { "a common PNP transistor" };
                found += 1;
            }
        }
        match found {
            0 => self.say(part, Grade::Out, "which pin is which isn't known"),
            _ => self.say(part, Grade::Known, says),
        }
    }

    fn relay(&mut self, part: u32) {
        let Some(own) = relay::of(&self.view, part) else {
            return self.say(part, Grade::Out, "which pins are its coil isn't known");
        };
        let ohms = own.ohms();
        for [a, b] in &own.coils {
            self.join(part, *a, *b, ohms);
        }
        let volts = own.volts;
        let usual = if own.is_known { "as usual for its kind" } else { "as usual for small ones" };
        let says = match own.is_told {
            true => format!("its coil of {volts} V taken as {ohms:.0} Ω, {usual}, its contacts as open"),
            false => format!(
                "its coil taken as {ohms:.0} Ω, made for {volts} V, which is a guess, its contacts as open"
            ),
        };
        self.say(part, Grade::Guess, says);
    }

    /// What a chip takes from its supplies, and its amplifiers.
    pub fn chip(&mut self, part: u32) {
        let v = self.view;
        if let Some(own) = known::shunt(&v.names(part)) {
            return self.shunt(part, own);
        }
        // Current sensors carry the current that they measure.
        if let Some(fit) = crate::live::fit(&v, part) {
            let pads = v.by_number(part);
            for ([a, b], ohms) in &fit.meters {
                self.join(part, pads[*a], pads[*b], *ohms);
            }
        }
        let known = v.known(part);
        let supplies = self.supplies(part);
        let is_amplifier = matches!(
            known.map(|k| k.kind),
            Some(ChipKind::Amplifiers(_) | ChipKind::Comparators(_))
        );
        if let Some(known) = known.filter(|_| is_amplifier) {
            return self.amplifiers(part, known);
        }
        let pins = v.by_number(part).len();
        if known.is_none() && v.is_plug(part) {
            return;
        }
        let (normal, most) = known.map_or_else(|| rough(pins), |k| k.amps);
        // One module on two connectors.
        let twins = v.twins(part).filter(|&p| !self.supplies(p).is_empty()).count().max(1) as f64;
        let (normal, most) = (normal / twins, most / twins);
        if supplies.is_empty() {
            if v.part(part).kind == Kind::Chip {
                self.say(part, Grade::Out, "which pins bring its power isn't known");
            }
            return;
        }
        // A battery that only keeps the clock alive gives nearly nothing.
        let is_kept = |pads: &[PadRef]| {
            supplies.len() > 1
                && pads.iter().all(|&r| is_called(&v.pin(r), &["VBAT", "VBACKUP", "VRTC", "VBCKP"]))
        };
        // The analog side of a processor takes little.
        let is_program = known.is_some_and(|k| k.kind == ChipKind::Program);
        let weight = |pads: &Vec<PadRef>| {
            let analog = ["VDDA", "AVDD", "AVCC", "VREF", "VREF+", "ADC_AVDD", "USB_VDD"];
            let is_small = is_program && pads.iter().all(|&r| is_called(&v.pin(r), &analog));
            pads.len() as f64 * if is_small { 0.05 } else { 1.0 }
        };
        let sum: f64 = supplies.iter().filter(|p| !is_kept(p)).map(weight).sum();
        let ground = v.ground(part);
        for pads in &supplies {
            let share = if is_kept(pads) { 1e-4 } else { weight(pads) / sum };
            let does = Does::Load { normal: normal * share, most: most * share, volts: 1.0 };
            self.add(part, does, [End::Pad(pads[0]), ground]);
        }
        let amps = format!("{} normally, {} at most", crate::amps(normal), crate::amps(most));
        match known.map(|k| k.kind) {
            Some(ChipKind::Program) => {
                self.say(
                    part,
                    Grade::Known,
                    format!("only as a load: {amps}. What it does is up to its program"),
                );
            }
            Some(ChipKind::Protector) => {
                self.protect(part);
                self.say(part, Grade::Known, format!("lets the battery through, and takes {amps}"));
            }
            Some(_) => self.say(part, Grade::Known, format!("only as a load: {amps}")),
            None => {
                self.say(part, Grade::Guess, format!("only as a load, guessed by its size: {amps}"))
            }
        }
    }

    /// The pads through which a chip gets its power, by net.
    pub fn supplies(&self, part: u32) -> Vec<Vec<PadRef>> {
        let v = self.view;
        let is_above = |r: PadRef| v.intent.net(v.net(r)).volts.is_none_or(|volts| volts > 0.0);
        let fits = |r: PadRef| {
            let pad = v.roles.pad(r);
            let name = v.pin(r);
            let is_other = matches!(v.kind(r), NetKind::Ground | NetKind::None)
                || v.is_out(r)
                || v.is_low(v.net(r));
            let is_below = is_called(&name, &["V-", "VEE", "VS-", "VSS", "GND"]);
            let gives = is_called(&name, &["OUT", "VOUT", "OUTPUT"]);
            if is_other || is_below || gives || !is_above(r) || v.is_own(v.net(r), part) {
                return false;
            }
            // Neither is the lamp of a display.
            if LAMP_PLUS.iter().chain(&LAMP_MINUS).any(|l| *l == name) {
                return false;
            }
            // The voltage for the other end of a memory's lines is no supply.
            if is_called(&name, &["ZQ", "VREF", "VREFCA", "VREFDQ", "REF"]) {
                return false;
            }
            use ecad_schematic::PinKind::*;
            if is_supply_pin(&name) {
                return true;
            }
            match pad.pin {
                Some(PowerIn) => true,
                Some(Input | Output | Bidirectional | TriState | OpenCollector | OpenEmitter) => {
                    false
                }
                _ if name.is_empty() => v.kind(r) == NetKind::Supply,
                _ => is_called(&name, &SUPPLY_PINS),
            }
        };
        let found = v.by_net(part, fits);
        if !found.is_empty() {
            return found;
        }
        // Without names of any use, whatever is on a supply.
        let is_told =
            v.pads(part).any(|r| !v.pin(r).is_empty() && v.pin(r) != v.roles.pad(r).number);
        v.by_net(part, |r| !is_told && v.kind(r) == NetKind::Supply && is_above(r))
    }

    fn amplifiers(&mut self, part: u32, known: known::Chip) {
        let v = self.view;
        if let Some(own) = triangle::of(&v, part) {
            let pads = v.by_number(part);
            let end = |k: usize| End::Pad(pads[k]);
            let places: Vec<_> = own.places.iter().map(|p| p.map(end)).collect();
            let is_open = own.is_comparator.then_some(own.is_open);
            return self.triangles(part, known.amps, is_open, &places, [end(own.high), end(own.low)]);
        }
        let pins = v.by_number(part);
        let (count, is_comparator) = match known.kind {
            ChipKind::Amplifiers(n) => (n, false),
            ChipKind::Comparators(n) => (n, true),
            _ => return,
        };
        // Plus, minus and output of each, then the supplies. All makers use the same places.
        let places: (&[[u32; 3]], [u32; 2]) = match (count, pins.len(), is_comparator) {
            (1, 8, _) => (&[[3, 2, 6]], [7, 4]),
            (1, 5, _) => (&[[3, 4, 1]], [5, 2]),
            (2, 8 | 9, _) => (&[[3, 2, 1], [5, 6, 7]], [8, 4]),
            (4, 14, false) => (&[[3, 2, 1], [5, 6, 7], [10, 9, 8], [12, 13, 14]], [4, 11]),
            (4, 14, true) => (&[[5, 4, 2], [7, 6, 1], [9, 8, 14], [11, 10, 13]], [3, 12]),
            _ => return self.say(part, Grade::Out, "which pin is which isn't known"),
        };
        let pad = |number: u32| {
            let number = number.to_string();
            pins.iter().copied().find(|&r| v.roles.pad(r).number == number)
        };
        let end = |number: u32| pad(number).map_or(End::Ground, End::Pad);
        let own: Vec<_> = places.0.iter().map(|p| p.map(end)).collect();
        self.triangles(part, known.amps, is_comparator.then_some(true), &own, places.1.map(end));
    }

    /// Amplifiers, or comparators, which only pull down or not. Plus, minus and output of each, then
    /// the supplies.
    fn triangles(
        &mut self,
        part: u32,
        (normal, most): (f64, f64),
        is_open: Option<bool>,
        places: &[[End; 3]],
        [high, low]: [End; 2],
    ) {
        let v = self.view;
        self.add(part, Does::Load { normal, most, volts: 1.0 }, [high, low]);
        for &[plus, minus, output] in places {
            let does = is_open.map_or(Does::Amplifier, |is_open| Does::Comparator { is_open });
            // One without anything at its inputs would only be in the way.
            if plus.net(&v).is_some() && minus.net(&v).is_some() {
                self.add(part, does, [plus, minus, output, high, low]);
            }
        }
        let what = if is_open.is_some() { "comparators" } else { "amplifiers" };
        self.say(part, Grade::Known, format!("ideal {what} that take {}", crate::amps(normal)));
    }
}

/// What a chip of which nothing is known takes, by the number of its pins.
fn rough(pins: usize) -> (f64, f64) {
    match pins {
        0..=8 => (0.002, 0.01),
        9..=20 => (0.005, 0.03),
        21..=64 => (0.03, 0.1),
        65..=200 => (0.1, 0.5),
        _ => (0.5, 2.0),
    }
}

/// Whether a net is one that parts take power from.
pub(crate) fn is_supply(view: &View, net: NetId) -> bool {
    view.roles.kind(net) == NetKind::Supply
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_resistances() {
        for (text, want) in [
            ("4k7", 4700.0),
            ("9x1K", 1000.0),
            ("NTC 10k", 1e4),
            ("R010", 0.01),
            ("120 Ohm", 120.0),
            ("0R", 0.0),
            ("10k 1%", 1e4),
            ("R_10k", 1e4),
            ("R1206_10K_1%_0.25W", 1e4),
            ("0603 22", 22.0),
        ] {
            assert!((ohms(text).unwrap() - want).abs() < 1e-9, "{text}");
        }
        assert_eq!(ohms("DNP"), None);
    }

    #[test]
    fn reads_zeners() {
        for (text, want) in [
            ("BZX84-C5V1", 5.1),
            ("1N4733A", 5.1),
            ("MMSZ5246BS-7-F", 16.0),
            ("1N5231", 5.1),
            ("ZENER 12V", 12.0),
            ("BZT52C3V3", 3.3),
            ("ZENER 3.6V", 3.6),
            ("BZT52B15SV-T", 15.0),
            ("BZX84C12", 12.0),
            ("MMSZ15T1G SOD-123 2.4V TO 56V", 15.0),
            ("MM3Z4V7", 4.7),
        ] {
            assert_eq!(zener_volts(text), Some(want), "{text}");
        }
    }

    #[test]
    fn tells_diodes_apart() {
        assert!(is_schottky("B5817W_C7420328") && is_schottky("SS34") && is_schottky("BAT54C"));
        assert!(!is_schottky("1N4148") && !is_schottky("BAS16J_135"));
    }

    #[test]
    fn knows_colours() {
        for (text, volts, is_known) in [
            ("CW5000K", 3.0, true),
            ("LED 2700K", 3.0, true),
            ("GREEN", 2.4, true),
            ("LED_0603_1608METRIC", 1.9, false),
            ("RED", 1.9, true),
        ] {
            assert_eq!(light(text), (volts, is_known), "{text}");
        }
    }
}
