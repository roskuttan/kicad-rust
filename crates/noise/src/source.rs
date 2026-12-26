//! What is sent over each net, as far as it matters for noise: how quick, how steep, and how often.

use ecad_advice::Advisor;
use ecad_board::{Board, NetId};
use ecad_channel::Traffic;
use ecad_intent::{Bus, Duty, MemoryKind, is_clock};
use ecad_roles::Kind;
use std::f64::consts::PI;

/// How a signal goes up and down.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Beat {
    /// All the time, so many times in a second. All that it sends is at multiples of that.
    Clock(f64),
    /// Ones and zeros by chance, so many in a second. That spreads over all frequencies.
    Data(f64),
}

/// How it is known how quick a signal is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Known {
    /// The person said so.
    Told,
    /// A name or a part on the board says it.
    Named,
    /// The most that such a bus does.
    Usual,
    /// Nothing says it.
    Guessed,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Source {
    pub beat: Beat,
    pub traffic: Traffic,
    pub known: Known,
}

/// A clock that nothing tells the speed of, in hertz.
const CLOCK: f64 = 25e6;
/// What a receiver for noise hears at once: up to 1 GHz and above, in hertz.
const HEARS: [f64; 2] = [120e3, 1e6];
/// By how much a quasi-peak detector shows more than the mean power of what comes by chance.
const BY_CHANCE: f64 = 2.0;
/// How far a clock is from being on for just half of the time.
const UNEVEN: f64 = 0.02;

/// `25MHz`, `12.288M` or `CLK_100MHZ` as hertz.
pub fn hertz_in(text: &str) -> Option<f64> {
    let text = text.to_uppercase();
    let is_number = |c: char| c.is_ascii_digit() || c == '.';
    let mut rest = &text[..];
    while let Some(from) = rest.find(|c: char| c.is_ascii_digit()) {
        let own = &rest[from..];
        let to = own.find(|c| !is_number(c)).unwrap_or(own.len());
        let (number, unit) = own.split_at(to);
        let unit = unit.trim_start();
        let after = |n: usize| unit[n..].chars().next().is_none_or(|c| !c.is_ascii_alphanumeric());
        let by = match unit {
            u if u.starts_with("MHZ") => Some(1e6),
            u if u.starts_with("KHZ") => Some(1e3),
            u if u.starts_with("GHZ") => Some(1e9),
            u if u.starts_with('M') && after(1) => Some(1e6),
            _ => None,
        };
        if let (Some(by), Ok(v)) = (by, number.parse::<f64>())
            && v > 0.0
        {
            return Some(v * by);
        }
        rest = &own[to..];
    }
    None
}

impl Source {
    /// Of a net, by its bus and what it does at a memory. `told` is what the person says of its speed: bits in a
    /// second, or of a clock how often it goes up. `None` for what sends no fast ones and zeros, and for what
    /// nothing is known of.
    pub fn of(advisor: &Advisor, board: &Board, net: NetId, duty: Option<Duty>, told: Option<f64>) -> Option<Source> {
        let line = advisor.intent.line(net);
        let bus = line.iter().map(|&n| advisor.intent.net(n).bus).find(|b| !matches!(b, Bus::Unknown | Bus::Slow));
        let is_named = || line.iter().any(|&n| is_clock(&board.nets[n.0 as usize]));
        let bus = match (bus, told) {
            (Some(b), _) => b,
            // Whoever tells the speed of a line wants to know about it.
            (None, Some(_)) if is_named() => Bus::Clock,
            (None, Some(_)) => Bus::Unknown,
            (None, None) => return None,
        };
        let logic = |edge: f64, volts: f64| Traffic {
            speed: 0.0, edge, ohms: 45.0, volts, again: 1.0, end: None, pin: (5e-12, 30e-12), limit: None,
        };
        let edge = bus.needs().edge * 1e-12;
        let source = |beat, traffic, known| Some(Source { beat, traffic, known });
        // By a name of the line, or by the part that makes it.
        let named = || {
            let by_name = line.iter().find_map(|&n| hertz_in(&board.nets[n.0 as usize]));
            by_name.or_else(|| {
                let pads = line.iter().flat_map(|n| &advisor.roles.nets[n.0 as usize].pads);
                let makers = pads.filter(|p| advisor.roles.parts[p.part as usize].kind == Kind::Crystal);
                makers.filter_map(|p| hertz_in(board.footprints[p.part as usize].field("Value")?)).next()
            })
        };
        let (beat, traffic) = match bus {
            Bus::Clock | Bus::ClockPair => {
                let traffic = match bus {
                    Bus::Clock => logic(edge, 3.3),
                    // As LVDS and HCSL have it.
                    _ => Traffic { ohms: 50.0, end: Some(50.0), pin: (1e-12, 30e-12), ..logic(edge, 1.4) },
                };
                let is_pcie = || line.iter().any(|&n| board.nets[n.0 as usize].to_uppercase().contains("PCI"));
                let (hertz, known) = match (told, named()) {
                    (Some(t), _) => (t, Known::Told),
                    (None, Some(n)) => (n, Known::Named),
                    _ if is_pcie() => (100e6, Known::Usual),
                    _ => (CLOCK, Known::Guessed),
                };
                return source(Beat::Clock(hertz), traffic, known);
            }
            Bus::Unknown => (Beat::Data(told?), logic(edge.min(0.3 / told?), 3.3)),
            Bus::Memory(MemoryKind::Sdram) => match duty {
                Some(Duty::Clock) => (Beat::Clock(133e6), logic(edge, 3.3)),
                Some(Duty::Slow) => return None,
                _ => (Beat::Data(133e6), logic(edge, 3.3)),
            },
            // 100BASE-TX: 125 million steps in a second, 1 V up and down.
            Bus::Ethernet => {
                let traffic = Traffic { ohms: 50.0, end: Some(50.0), pin: (3e-12, 30e-12), ..logic(edge, 2.0) };
                (Beat::Data(125e6), traffic)
            }
            _ => {
                let traffic = Traffic::of(bus, duty)?;
                let speed = traffic.speed;
                let beat = match (duty, bus) {
                    (Some(Duty::Slow), _) => return None,
                    // Two bits for each time that it goes up and down.
                    (Some(Duty::Clock | Duty::Strobe), _) => Beat::Clock(speed / 2.0),
                    (_, Bus::Rgmii | Bus::Mipi) if is_named() => Beat::Clock(speed / 2.0),
                    // One time up and down for the ten bits of a colour, and for the seven of a display's line.
                    (_, Bus::Hdmi) if is_named() => Beat::Clock(speed / 10.0),
                    (_, Bus::Lvds) if is_named() => Beat::Clock(speed / 7.0),
                    (_, Bus::SdCard | Bus::Qspi | Bus::Spi) if is_named() => Beat::Clock(speed),
                    _ => Beat::Data(speed),
                };
                (beat, traffic)
            }
        };
        match (told, beat) {
            (Some(t), Beat::Clock(_)) => source(Beat::Clock(t), traffic, Known::Told),
            (Some(t), Beat::Data(_)) => source(Beat::Data(t), traffic, Known::Told),
            _ => source(beat, traffic, Known::Usual),
        }
    }

    /// The highest frequency at work in it, which says up to where a device has to be measured.
    pub fn quickest(&self) -> f64 {
        match self.beat {
            Beat::Clock(f) => f,
            Beat::Data(bits) => bits / 2.0,
        }
    }

    /// Where it sends between two frequencies: a clock at its multiples, other signals everywhere.
    pub fn places(&self, from: f64, to: f64, all: &[f64]) -> Vec<f64> {
        match self.beat {
            Beat::Clock(f) => ((from / f).ceil().max(1.0) as usize..=(to / f) as usize).map(|n| n as f64 * f).collect(),
            Beat::Data(_) => all.iter().copied().filter(|f| (from..=to).contains(f)).collect(),
        }
    }

    /// How much of it a receiver for noise shows at a frequency, as a part of the whole step from a zero to a
    /// one. `slower` makes the edges take longer.
    pub fn part(&self, hertz: f64, slower: f64) -> f64 {
        // From 10 % to 90 % are four fifths of an edge.
        let edge = PI * hertz * self.traffic.edge * slower / 0.8;
        let edge = if edge < 1e-3 { 1.0 } else { edge.min(PI / 2.0).sin() / edge };
        match self.beat {
            Beat::Clock(f) => {
                let n = (hertz / f).round().max(1.0);
                // Only every other one, if it is on for half of the time.
                let on = if n as u64 % 2 == 1 { 1.0 } else { (PI * n * UNEVEN).sin().abs().max(PI * UNEVEN) };
                2f64.sqrt() / (PI * n) * on * edge
            }
            Beat::Data(bits) => {
                let (hears, by) = if hertz < 1e9 { (HEARS[0], BY_CHANCE) } else { (HEARS[1], 1.0) };
                let bit = (PI * hertz / bits).max(1.0);
                (hears / (2.0 * bits)).sqrt() / bit * edge * by
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frequencies_in_names() {
        assert_eq!(hertz_in("CLK_100MHZ"), Some(100e6));
        assert_eq!(hertz_in("ABM8-25.000MHZ-B2-T"), Some(25e6));
        assert_eq!(hertz_in("12.288M"), Some(12.288e6));
        assert_eq!(hertz_in("REFCLK0"), None);
        assert_eq!(hertz_in("74LVC1G04"), None);
    }
}
