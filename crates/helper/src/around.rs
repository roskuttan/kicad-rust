//! What hangs on the pins of a chip.

use crate::view::{Chip, Kind, Pin, View};
use ecad_roles::NetKind;
use ecad_schematic::PinKind;
use std::collections::BTreeMap;

/// What is on the other side of a supporting part.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Far {
    Ground,
    Supply,
    /// Another pin of the same chip, by its plain name.
    Pin(String),
    /// Something else, so that the part is in the way of a signal.
    Signal,
}

/// What a pin is connected to when all supporting parts are left out.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum State {
    Open,
    /// Other parts are on it.
    Used,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Hang {
    /// A place in `Chip::pins`.
    pub pin: usize,
    pub kind: Kind,
    pub far: Far,
    /// A place in `View::supports`.
    pub support: usize,
}

/// A supply of a chip with the pins on it and its capacitors to ground.
#[derive(Clone, PartialEq, Debug)]
pub struct Supply {
    pub net: usize,
    pub pins: Vec<usize>,
    /// Places in `View::supports`.
    pub capacitors: Vec<usize>,
}

/// The name of a pin without what makes it one of many: `VDD_3` and `VDD` are the same, and
/// `~{RESET}` is `RESET`.
pub fn plain(name: &str) -> String {
    // `V_{OUT}` is drawn with small letters, but means the same.
    let name: String = name
        .replace("_{", "")
        .to_uppercase()
        .chars()
        .filter(|c| !matches!(c, '~' | '{' | '}' | ' '))
        .collect();
    match name.rsplit_once('_') {
        Some((a, b)) if !a.is_empty() && b.chars().all(|c| c.is_ascii_digit()) => a.to_owned(),
        _ => name,
    }
}

/// The same with `#` for numbers: `GPIO12` and `GPIO3` are alike.
pub fn alike(plain: &str) -> String {
    let mut out = String::with_capacity(plain.len());
    for c in plain.chars() {
        let c = if c.is_ascii_digit() { '#' } else { c };
        if c != '#' || !out.ends_with('#') {
            out.push(c);
        }
    }
    out
}

impl View {
    /// How each net is used without the supporting parts, by its place in `Nets::all`.
    pub fn users(&self) -> Vec<usize> {
        let mut out = self.others.clone();
        for c in &self.chips {
            c.pins.iter().filter_map(|p| p.net).for_each(|n| out[n] += 1);
        }
        out
    }

    /// Nothing for pins straight on a supply or on ground.
    pub fn state(&self, chip: usize, pin: usize, users: &[usize]) -> Option<State> {
        match self.chips[chip].pins[pin].net {
            Some(n) if self.kinds[n] != NetKind::Signal => None,
            Some(n) if users[n] > 1 => Some(State::Used),
            _ => Some(State::Open),
        }
    }

    /// The parts on the signal pins of a chip.
    pub fn hangs(&self, chip: usize) -> Vec<Hang> {
        let pins = &self.chips[chip].pins;
        let mut first: BTreeMap<usize, usize> = BTreeMap::new();
        for (i, p) in pins.iter().enumerate() {
            if let Some(n) = p.net.filter(|n| self.kinds[*n] == NetKind::Signal) {
                first.entry(n).or_insert(i);
            }
        }
        let mut out = Vec::new();
        for (k, s) in self.supports.iter().enumerate() {
            for (near, far) in [(s.nets[0], s.nets[1]), (s.nets[1], s.nets[0])] {
                let Some(&pin) = first.get(&near) else { continue };
                // Many crystals have a resistor between them and the pin that drives them.
                let far = match s.kind {
                    Kind::Crystal if !first.contains_key(&far) => {
                        self.behind_resistor(far, &first).unwrap_or(far)
                    }
                    _ => far,
                };
                let far = match self.kinds[far] {
                    NetKind::Ground => Far::Ground,
                    NetKind::Supply => Far::Supply,
                    _ => first
                        .get(&far)
                        .map_or(Far::Signal, |&p| Far::Pin(alike(&plain(&pins[p].name)))),
                };
                out.push(Hang { pin, kind: s.kind, far, support: k });
            }
        }
        out
    }

    fn behind_resistor(&self, net: usize, first: &BTreeMap<usize, usize>) -> Option<usize> {
        let resistors =
            self.supports.iter().filter(|s| s.kind == Kind::Resistor && s.nets.contains(&net));
        let mut ends = resistors.map(|s| if s.nets[0] == net { s.nets[1] } else { s.nets[0] });
        ends.find(|n| first.contains_key(n))
    }

    /// The other pin of a chip that a part goes to, by the name that [`Far::Pin`] has.
    pub fn mate(&self, chip: usize, pin: usize, name: &str) -> Option<usize> {
        let pins = &self.chips[chip].pins;
        let near = &pins[pin];
        let fits = |p: &usize| {
            let other = &pins[*p];
            *p != pin
                && (other.net.is_none() || other.net != near.net)
                && alike(&plain(&other.name)) == *name
        };
        // Of `CAP1+` and `CAP2+`, the one with the numbers of this pin. Of the four outputs of
        // four amplifiers, the one of the same amplifier.
        let digits = |n: &str| n.chars().filter(char::is_ascii_digit).collect::<String>();
        let own = digits(&near.name);
        let all = (0..pins.len()).filter(fits);
        all.min_by_key(|&p| {
            (pins[p].unit != near.unit, digits(&pins[p].name) != own, p.abs_diff(pin))
        })
    }

    /// Whether a pin takes in or gives out power, and is not just held high.
    fn is_power(chip: &Chip, p: &Pin) -> bool {
        let takes = |p: &Pin| matches!(p.kind, PinKind::PowerIn | PinKind::PowerOut);
        // Of pins on top of each other, only one is marked as a supply.
        takes(p)
            || NetKind::of_name(&plain(&p.name)) == Some(NetKind::Supply)
            || (p.kind == PinKind::Passive
                && chip.pins.iter().any(|q| takes(q) && q.name == p.name))
    }

    /// The supplies of all chips. Each capacitor belongs to the chip that it is drawn next to.
    pub fn supplies(&self) -> Vec<Vec<Supply>> {
        let mut out: Vec<Vec<Supply>> = Vec::new();
        for c in &self.chips {
            let mut own: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
            for (i, p) in c.pins.iter().enumerate() {
                let net =
                    p.net.filter(|n| self.kinds[*n] == NetKind::Supply && View::is_power(c, p));
                if let Some(n) = net {
                    own.entry(n).or_default().push(i);
                }
            }
            let own =
                own.into_iter().map(|(net, pins)| Supply { net, pins, capacitors: Vec::new() });
            out.push(own.collect());
        }
        for (k, s) in self.supports.iter().enumerate().filter(|(_, s)| s.kind == Kind::Capacitor) {
            let net = match s.nets.map(|n| self.kinds[n]) {
                [NetKind::Supply, NetKind::Ground] => s.nets[0],
                [NetKind::Ground, NetKind::Supply] => s.nets[1],
                _ => continue,
            };
            let mut best: Option<(f64, usize, usize)> = None;
            for (c, own) in out.iter().enumerate() {
                let Some(place) = own.iter().position(|o| o.net == net) else { continue };
                for (sheet, at) in &self.chips[c].drawn {
                    let d = (at[0] - s.at[0]).hypot(at[1] - s.at[1]);
                    if *sheet == s.sheet && best.is_none_or(|b| d < b.0) {
                        best = Some((d, c, place));
                    }
                }
            }
            // Large designs often have all capacitors on a page of their own. They go to the chip
            // with the most pins on that supply.
            let most = || {
                let all = out
                    .iter()
                    .enumerate()
                    .flat_map(|(c, own)| own.iter().enumerate().map(move |(p, o)| (c, p, o)));
                let own = all.filter(|(_, _, o)| o.net == net);
                own.max_by_key(|(c, _, o)| (o.pins.len(), std::cmp::Reverse(*c)))
                    .map(|(c, p, _)| (0.0, c, p))
            };
            if let Some((_, c, place)) = best.or_else(most) {
                out[c][place].capacitors.push(k);
            }
        }
        out
    }
}
