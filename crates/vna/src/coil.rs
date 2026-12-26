//! A coil with its capacitor: at which frequency it rings, and what is missing. The words are the same on
//! the command line and in the window.

use ecad_advice::Advisor;
use ecad_antenna::{Band, Coil, NFC};
use ecad_board::{Board, NetId};
use ecad_roles::{Kind, NetKind};
use ecad_sim::Complex;
use ecad_wave::Touchstone;
use ecad_wave::dense::Square;
use ecad_wave::touchstone::reflection;
use std::f64::consts::PI;

/// How far the inductance was off from published, measured windings.
const OFF: &str = "0.6 to 1.3 %";

/// What of the inductance the copper nearby may take before a reader notices.
const FEW: f64 = 0.1;
const MUCH: f64 = 0.35;

/// This close to the capacitor it wants, a coil is tuned.
const CLOSE: f64 = 0.03;

/// A coil as it is on its board.
#[derive(Clone, Debug)]
pub struct Tuning {
    /// From where to where it goes, and around how often.
    pub name: String,
    /// Where it has to ring.
    pub hertz: f64,
    pub henries: f64,
    pub ohms: f64,
    turns: f64,
    /// The part of its inductance that copper nearby takes.
    taken: f64,
    /// Between its own turns, and in capacitors on the board, in farads.
    own: f64,
    fitted: f64,
}

/// What a coil needs with a certain chip.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Need {
    Nothing,
    /// So many farads more between its ends.
    More(f64),
    /// It rings too low, at this frequency. So many turns would be right.
    Fewer { hertz: f64, turns: f64 },
}

/// Capacitors that are fitted between the ends of a coil, in farads, also those over ground.
fn fitted(advisor: &Advisor, board: &Board, [a, b]: [NetId; 2]) -> f64 {
    let (mut between, mut to_ground) = (0.0, [0.0; 2]);
    for (part, f) in advisor.roles.parts.iter().zip(&board.footprints) {
        let value = f.field("Value").and_then(ecad_roles::value::farads);
        let (Kind::Capacitor, [p, q], Some(value)) = (part.kind, &part.pads[..], value) else { continue };
        let is_ground = |n: NetId| advisor.roles.kind(n) == NetKind::Ground;
        for (x, y) in [(p.net, q.net), (q.net, p.net)] {
            match (x == a, x == b) {
                (true, false) if y == b => between += value,
                (true, false) if is_ground(y) => to_ground[0] += value,
                (false, true) if is_ground(y) => to_ground[1] += value,
                _ => {}
            }
        }
    }
    let [x, y] = to_ground;
    between + if x + y > 0.0 { x * y / (x + y) } else { 0.0 }
}

fn pico(farads: f64) -> String {
    let v = farads * 1e12;
    if v < 10.0 { format!("{v:.1} pF") } else { format!("{v:.0} pF") }
}

impl Tuning {
    /// The band is the one of the coil's name, or that of NFC, if none is given.
    pub fn of(advisor: &Advisor, board: &Board, coil: &Coil, band: Option<[f64; 2]>) -> Tuning {
        let net = |n: NetId| board.nets.get(n.0 as usize).map_or("no net", |n| n.trim_start_matches('/'));
        let hertz = band.or(coil.band.map(|b: Band| [b.from, b.to])).map_or(NFC.middle(), |b| (b[0] * b[1]).sqrt());
        let ([alone, _], [henries, ohms]) = (Coil::of(&coil.alone, hertz), Coil::of(&coil.on_board, hertz));
        let ends = coil.ends.map(|e| {
            let f = &board.footprints[e.part as usize];
            format!("{}.{}", f.reference(), f.pads[e.pad as usize].number)
        });
        let is_one = coil.nets[0] == coil.nets[1];
        let nets = if is_one { net(coil.nets[0]).to_owned() } else { coil.nets.map(net).join(" and ") };
        let name = format!(
            "Coil from {} to {} on {nets}: {:.1} turns, {:.0} by {:.0} mm",
            ends[0], ends[1], coil.turns, coil.size[0], coil.size[1]
        );
        let fitted = if is_one { 0.0 } else { fitted(advisor, board, coil.nets) };
        let (turns, taken, own) = (coil.turns, 1.0 - henries / alone, coil.capacitance);
        Tuning { name, hertz, henries, ohms, turns, taken, own, fitted }
    }

    fn turn(&self) -> f64 {
        2.0 * PI * self.hertz
    }

    /// All that has to be between its ends, in farads.
    pub fn wanted(&self) -> f64 {
        1.0 / (self.turn().powi(2) * self.henries)
    }

    /// What is not there yet without its chip, in farads.
    pub fn missing(&self) -> f64 {
        (self.wanted() - self.own - self.fitted).max(0.0)
    }

    /// What it needs if its chip brings some farads.
    pub fn need(&self, chip: f64) -> Need {
        let (wanted, known) = (self.wanted(), self.own + self.fitted + chip);
        match wanted - known {
            v if v.abs() <= CLOSE * wanted => Need::Nothing,
            v if v > 0.0 => Need::More(v),
            _ => {
                let by = (wanted / known).sqrt();
                Need::Fewer { hertz: self.hertz * by, turns: self.turns * by }
            }
        }
    }

    pub fn about_need(&self, chip: f64) -> String {
        let with = format!("With {} in the chip", pico(chip));
        match self.need(chip) {
            Need::Nothing => format!("{with} it is tuned."),
            Need::More(v) => {
                format!("{with}, fit {} more between its ends, or {} from each end to ground.", pico(v), pico(2.0 * v))
            }
            Need::Fewer { hertz, turns } => format!(
                "{with} it rings too low, at {:.2} MHz, and no capacitor can help. Why: too many turns. About {turns:.1} would be right.",
                hertz / 1e6
            ),
        }
    }

    pub fn about_coil(&self) -> String {
        let (henries, ohms) = (self.henries, self.ohms);
        let good = self.turn() * henries / ohms;
        format!("{:.3} uH and {ohms:.1} ohms at {:.2} MHz, so its Q is {good:.0}.", henries * 1e6, self.hertz / 1e6)
    }

    pub fn about_wanted(&self) -> String {
        let parts = match self.fitted > 0.0 {
            true => format!(", and the capacitors on the board {}", pico(self.fitted)),
            false => String::new(),
        };
        format!(
            "To ring at {:.2} MHz it wants {} between its ends. Its own turns bring about {}{parts}.",
            self.hertz / 1e6,
            pico(self.wanted()),
            pico(self.own)
        )
    }

    /// Whether copper nearby spoils it.
    pub fn is_spoiled(&self) -> bool {
        self.taken > MUCH
    }

    /// What copper nearby does to it, if that is worth a word.
    pub fn about_copper(&self) -> Option<String> {
        let how = match self.taken {
            t if t > MUCH => "So a phone or card reader will hardly reach it",
            t if t > FEW => "So it is read from less far away",
            _ => return None,
        };
        Some(format!(
            "Copper near it takes {:.0} % of its inductance: whirls of current in it work against the coil. {how}. Keep its inside and a few mm around it free of copper, on all layers.",
            self.taken * 100.0
        ))
    }

    pub fn how_sure() -> String {
        format!(
            "Five windings on boards that others built and measured were off by {OFF}. A phone or metal held to it changes it by much more, so leave a place for a capacitor."
        )
    }

    /// What an analyzer would see of it, with so many farads more between its ends.
    pub fn seen(&self, more: f64) -> Touchstone {
        let hertz: Vec<f64> = (0..=400).map(|i| self.hertz * (0.4 + 1.2 * f64::from(i) / 400.0)).collect();
        let back = |&f: &f64| {
            let turn = 2.0 * PI * f;
            let track = Complex::new(self.ohms * (f / self.hertz).sqrt(), turn * self.henries);
            let all = Complex::from(1.0) / track + Complex::new(0.0, turn * (self.own + self.fitted + more));
            Square { size: 1, values: vec![reflection(Complex::from(1.0) / all, 50.0)] }
        };
        Touchstone { values: hertz.iter().map(back).collect(), hertz, ohms: vec![50.0] }
    }
}
