//! What there is to say about an antenna, in the same words on the command line and in the window.

use crate::fit::Part;
use crate::setup::Radio;
use ecad_antenna::Far;
use ecad_board::Board;
use ecad_noise::limits;
use ecad_sim::Complex;
use ecad_wave::Touchstone;

/// How far the calculated frequency of an antenna was off from published, measured ones.
pub const OFF: &str = "0.4 to 5 %, and 12 % on a board only 0.4 mm thick";

/// A small part to fit, or to change.
#[derive(Clone, PartialEq, Debug)]
pub struct Fix {
    /// The part on the board, if there is a place for it.
    pub part: Option<u32>,
    pub text: String,
}

/// Which small parts bring more power into an antenna.
#[derive(Clone, PartialEq, Debug)]
pub enum Advice {
    /// Nothing gets there at all.
    Unreached,
    /// No part would make it more than 3 % better.
    Enough,
    Fixes { list: Vec<Fix>, has_places: bool, why: String },
}

fn ohms(z: Complex) -> String {
    let sign = if z.im < 0.0 { '-' } else { '+' };
    format!("{:.0} {sign} j{:.0} ohms", z.re, z.im.abs())
}

impl Radio {
    pub fn advice(&self, board: &Board) -> Advice {
        if self.now.least < 1e-3 && self.best.least < 1e-3 {
            return Advice::Unreached;
        }
        let used = self.best.parts.iter().filter(|p| **p != Part::None).count();
        if used == 0 || self.best.parts == self.now.parts || self.best.least_real < self.now.least_real + 0.03 {
            return Advice::Enough;
        }
        let end = |i: usize| if i == 1 { "at the antenna" } else { "on the side of the chip" };
        let mut list = Vec::new();
        for (k, (spot, part)) in self.spots.iter().zip(&self.best.parts).enumerate() {
            let is_series = spot.to.is_some();
            match self.fitted.get(k) {
                Some(&i) => {
                    let name = board.footprints[i as usize].reference();
                    let none = if is_series { "0 ohms".to_owned() } else { "leave it out".to_owned() };
                    let to = if *part == Part::None { none } else { part.to_string() };
                    let place = if is_series { "in the line" } else { "to ground" };
                    list.push(Fix { part: Some(i), text: format!("{name}: {to}, {place}") });
                }
                None if *part != Part::None => {
                    let place = if is_series {
                        "in the line, right at the antenna".to_owned()
                    } else {
                        format!("to ground, {}", end(spot.at))
                    };
                    list.push(Fix { part: None, text: format!("{part} {place}") });
                }
                None => {}
            }
        }
        let own = Complex::from(1.0) / self.fit.antenna[self.fit.hertz.len() / 2];
        let why = format!("in the middle of the band the antenna is {}, and the line wants 50", ohms(own));
        Advice::Fixes { list, has_places: !self.fitted.is_empty(), why }
    }
}

/// How much of the power goes out into the air, of that which gets in. `seen` is what comes back.
pub fn radiates(far: &Far, seen: &Touchstone) -> String {
    let back = seen.at(far.hertz).map_or(0.0, |s| s.at(0, 0).magnitude().powi(2));
    let entered = 1.0 - back.min(0.99);
    format!(
        "Of what gets in, {:.0} % go out into the air and the rest warms the board; {:+.1} dBi in the strongest direction",
        (far.out / entered * 100.0).min(100.0),
        10.0 * (far.gain / entered).max(1e-9).log10(),
    )
}

/// How well an antenna sends its frequency two and three times over, and so how weak a chip has to be there.
/// `far` holds both, `band` is what the radio is for.
pub fn overtones(far: &[Far], band: [f64; 2]) -> Vec<String> {
    // 47 CFR 15.247 and EN 300 328 are for these bands only.
    let is_wifi = band[0] >= 2400e6 && band[1] <= 2483.5e6;
    let is_fcc = is_wifi || band[0] >= 902e6 && band[1] <= 928e6;
    let mut out = Vec::new();
    for (f, times) in far.iter().zip([2.0, 3.0]) {
        let gain = 10.0 * f.gain.max(1e-9).log10();
        out.push(format!("{:.2} GHz: {gain:+.1} dBi as it is, without the parts that match it", f.hertz / 1e9));
        if is_fcc {
            let is_free = limits::is_kept_free(band[0] * times, band[1] * times);
            out.push(match is_free.then(|| limits::Rule::Fcc.at(f.hertz)).flatten() {
                Some(most) => {
                    let most = limits::power(most);
                    let chip = most - gain;
                    format!("  FCC 15.205 keeps this band free: {most:.1} dBm may go out on average, so the chip may give {chip:.0} dBm")
                }
                None => "  FCC 15.247: at least 20 dB below the signal itself".to_owned(),
            });
        }
        if is_wifi {
            out.push(format!("  EN 300 328: -30 dBm may go out, so the chip may give {:.0} dBm", -30.0 - gain));
        }
    }
    if !is_fcc {
        out.push("What is allowed there depends on the band and the country; no limit is built in for this one yet".to_owned());
    }
    out.push("What your chip gives is in its data sheet. If that is more, a low-pass between chip and antenna helps.".to_owned());
    out
}
