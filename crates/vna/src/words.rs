//! What there is to say about an antenna, in the same words on the command line and in the window.

use crate::fit::Part;
use crate::setup::Radio;
use ecad_board::Board;
use ecad_sim::Complex;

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
