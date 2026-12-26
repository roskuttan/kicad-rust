//! Displays, sensors, memories and other chips that talk over a few wires, as their data sheets say.
//!
//! A chip sees the edges at its pins, each at its moment, and answers with what its own pins do. It
//! knows nothing of the circuit around it. [`find`] gives the one that a name stands for.
//!
//! ```
//! let model = ecad_chips::find("24LC256-I/SN").unwrap();
//! assert_eq!(model.pins[..2], ["SDA|SDA/SCL", "SCL"]);
//! let mut chip = (model.make)("24LC256-I/SN");
//! chip.power(0.0, true, &mut Vec::new());
//! ```

mod air;
mod colour;
mod convert;
mod glow;
mod lamp;
mod letters;
mod one;
mod bus;
mod clock;
mod memory;
mod motion;
mod noise;
mod port;
mod screen;
mod servo;
pub mod steps;
mod slave;
mod waves;
mod wire;

pub use bus::{Bus, Swaps};
pub use servo::servo;
pub use wire::{Talks, Wire};

use std::fmt::Debug;

/// What a pin does to its net.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Drive {
    High,
    Low,
    /// Pulled up by a resistor in the chip.
    Weak,
    /// A voltage: this part of the supply, in 65535ths.
    Share(u16),
    #[default]
    Off,
}

impl Drive {
    pub fn of(is_high: bool) -> Drive {
        if is_high { Drive::High } else { Drive::Low }
    }
}

/// A pin that changes, so many seconds from now.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Change {
    pub pin: usize,
    pub to: Drive,
    pub after: f64,
}

/// Something of the world around that a chip feels, and that a person can set.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Feel {
    pub name: &'static str,
    pub unit: &'static str,
    pub least: f64,
    pub most: f64,
    pub value: f64,
}

/// An edge of a display as it is mounted.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Edge {
    #[default]
    Top,
    Right,
    Bottom,
    Left,
}

/// What a display shows, as it is mounted.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Screen {
    pub width: usize,
    pub height: usize,
    /// Where the program has the top of its picture.
    pub top: Edge,
    /// Red, green and blue of each dot, row by row.
    pub dots: Vec<[u8; 3]>,
}

impl Screen {
    /// The same picture, turned so that its upper edge gets there.
    pub fn turned(&self, to: Edge) -> Screen {
        let (w, h) = (self.width, self.height);
        let (width, height) = if matches!(to, Edge::Top | Edge::Bottom) { (w, h) } else { (h, w) };
        let from = |x: usize, y: usize| match to {
            Edge::Top => (x, y),
            Edge::Bottom => (w - 1 - x, h - 1 - y),
            Edge::Right => (y, h - 1 - x),
            Edge::Left => (w - 1 - y, x),
        };
        let dot = |i: usize| {
            let (x, y) = from(i % width, i / width);
            self.dots[y * w + x]
        };
        Screen { width, height, top: Edge::Top, dots: (0..width * height).map(dot).collect() }
    }

    /// The picture as somebody reads it who turns the display the way the program means it.
    pub fn upright(&self) -> Screen {
        self.turned(match self.top {
            Edge::Right => Edge::Left,
            Edge::Left => Edge::Right,
            same => same,
        })
    }
}

/// What a chip does. Moments are in seconds, pins by their places in [`Model::pins`].
pub trait Act: Debug + Send + Sync {
    /// The same chip in the same state.
    fn copy(&self) -> Box<dyn Act>;

    /// It gets power, or loses it. Without power it does nothing and forgets what it can.
    fn power(&mut self, now: f64, is_on: bool, out: &mut Vec<Change>);

    /// The level at one of its pins has changed, or is told for the first time.
    fn edge(&mut self, now: f64, pin: usize, is_high: bool, out: &mut Vec<Change>);

    /// Which of its pins lead anywhere, so that it needn't bother with the others. Told once.
    fn wires(&mut self, _used: &[bool]) {}

    /// When it does something at its pins by itself.
    fn due(&self) -> f64 {
        f64::INFINITY
    }

    fn wake(&mut self, _now: f64, _out: &mut Vec<Change>) {}

    /// What it feels.
    fn feels(&self) -> Vec<Feel> {
        Vec::new()
    }

    /// Changes what it feels, by its place in [`Act::feels`].
    fn feel(&mut self, _which: usize, _value: f64) {}

    /// What it shows. The panel of a display that isn't lit is black.
    fn screen(&self, _now: f64) -> Option<Screen> {
        None
    }

    /// The addresses that it answers to on I²C.
    fn addresses(&self) -> Vec<u8> {
        Vec::new()
    }

    /// What of its data sheet the program uses that isn't simulated here.
    fn misses(&self) -> Option<&'static str> {
        None
    }

    /// What the program does wrong with it, as the end of a sentence that begins with its name.
    fn warns(&self) -> Option<&'static str> {
        None
    }

    /// Which of all parts it is, so that no two have the same number or the same noise.
    fn seat(&mut self, _place: u32) {}

    /// Whether it has to know the voltages at its pins before it can go on at [`Act::due`].
    fn asks(&self) -> bool {
        false
    }

    /// Gets those voltages, by the pins of the model and then that of its supply, above its ground.
    fn hears(&mut self, _now: f64, _volts: &[f64]) {}

    /// What it takes from its supply now, for a chip whose [`Model::loads`] is set.
    fn amps(&self, _now: f64) -> f64 {
        0.0
    }

    /// Whether it is there at all. What is plugged in shows only once something speaks to it.
    fn is_there(&self) -> bool {
        true
    }

    /// How far it has turned, in degrees, for what turns.
    fn turned(&self, _now: f64) -> Option<f64> {
        None
    }

    /// The light that it gives, with 255 for the most of each colour.
    fn light(&self) -> Option<[u8; 3]> {
        None
    }
}

impl Clone for Box<dyn Act> {
    fn clone(&self) -> Self {
        // Not that of the box itself, which would go on for ever.
        (**self).copy()
    }
}

/// A chip or a small board that is known.
pub struct Model {
    /// How names of it begin. `#` stands for a digit.
    pub names: &'static [&'static str],
    /// What its pins are called. `SDO|MISO` has either name.
    pub pins: &'static [&'static str],
    /// The numbers of these pins in packages with so many pins, for boards without names of pins. 0
    /// where a package has none.
    pub numbers: &'static [(usize, &'static [u32])],
    /// Those of its pins that never drive.
    pub listens: &'static [usize],
    /// Those at which it has a resistor to its supply that it can switch.
    pub weak: &'static [usize],
    /// The supply from which on it works, in volts.
    pub least: f64,
    /// Where it sees high and low, as parts of the supply.
    pub sees: (f64, f64),
    /// What a pin resists that drives, in ohms.
    pub ohms: f64,
    /// What its pull-ups resist, in ohms.
    pub pull: f64,
    /// What is simulated of it and what isn't. Empty if it is all that a program can see.
    pub lacks: &'static str,
    /// How many of its first pins it can't do without.
    pub needs: usize,
    /// Those at which it gives a voltage.
    pub sets: &'static [usize],
    /// Whether its current is worth following, as [`Act::amps`] tells it.
    pub loads: bool,
    pub make: fn(&str) -> Box<dyn Act>,
}

/// The usual of those that are spoken to over I²C.
const PLAIN: Model = Model {
    names: &[],
    pins: &["SDA", "SCL"],
    numbers: &[],
    listens: &[1],
    weak: &[],
    least: 1.8,
    // Between the 0.3 and 0.7 that the standard promises, with the hysteresis that it asks for.
    sees: (0.55, 0.45),
    ohms: 60.0,
    pull: 100_000.0,
    lacks: "",
    needs: 2,
    sets: &[],
    loads: false,
    make: |_| unreachable!("every model makes its own"),
};

impl Model {
    /// The pin that a pad is, by what it is called and by its number in a package with so many pins.
    pub fn pin(&self, name: &str) -> Option<usize> {
        // The line above a name says nothing that isn't known here.
        let name = name.to_uppercase().replace("~{", "").replace('}', "");
        let bare = |own: &str| own.strip_prefix("~{").and_then(|o| o.strip_suffix('}')).is_some_and(|o| o == name);
        let is = |own: &&str, word: &str| own.split('|').any(|o| o == word || bare(o));
        // The whole name comes first, then the parts of one like `DO/IO1`.
        let whole = self.pins.iter().position(|p| is(p, &name));
        let mut words = name.split(|c: char| !c.is_ascii_alphanumeric() && c != '_');
        whole.or_else(|| words.find_map(|w| self.pins.iter().position(|p| is(p, w))))
    }

    /// The number of a pin in a package with so many of them.
    pub fn number(&self, pin: usize, count: usize) -> Option<u32> {
        let own = self.numbers.iter().find(|n| n.0 == count)?;
        Some(own.1[pin]).filter(|n| *n > 0)
    }
}

static MODELS: [&[Model]; 12] = [
    air::MODELS,
    clock::MODELS,
    colour::MODELS,
    convert::MODELS,
    lamp::MODELS,
    letters::MODELS,
    memory::MODELS,
    motion::MODELS,
    one::MODELS,
    port::MODELS,
    screen::MODELS,
    waves::MODELS,
];

/// How much of the start of a word fits a name, with `#` for a digit.
fn fits(word: &str, name: &str) -> bool {
    word.len() >= name.len()
        && word.bytes().zip(name.bytes()).all(|(w, n)| n == w || n == b'#' && w.is_ascii_digit())
}

/// The chip that a value or type stands for. The longest name counts. All in capitals.
pub fn find(names: &str) -> Option<&'static Model> {
    all_of(names).into_iter().next()
}

/// All that go by such a name. There are several where the same thing is sold with other pins, as
/// letter displays are, with and without a small board. The one with the fewest pins comes first.
pub fn all_of(names: &str) -> Vec<&'static Model> {
    let names = names.to_uppercase();
    let is_edge = |c: char| c.is_whitespace() || matches!(c, '_' | '/' | '(' | ')' | ',');
    for word in names.split(is_edge) {
        let bare = word.strip_prefix("SN").unwrap_or(word);
        let long = |m: &Model| {
            let own = m.names.iter().filter(|n| fits(word, n) || fits(bare, n));
            own.map(|n| n.len()).max().unwrap_or(0)
        };
        let all: Vec<_> = MODELS.iter().copied().flatten().map(|m| (long(m), m)).collect();
        let best = all.iter().map(|a| a.0).max().unwrap_or(0);
        if best > 0 {
            return all.into_iter().filter(|a| a.0 == best).map(|a| a.1).collect();
        }
    }
    Vec::new()
}

/// The names of all chips that are known here, as the starts of what people write.
pub fn names() -> impl Iterator<Item = &'static str> {
    MODELS.iter().copied().flatten().flat_map(|m| m.names.iter().copied())
}

/// The first number behind a text in a name, as the 256 of `24LC256`.
fn number_behind(name: &str, starts: &[&str]) -> Option<u32> {
    let name = name.to_uppercase();
    let rest = starts.iter().find_map(|s| name.find(s).map(|i| &name[i + s.len()..]))?;
    let from = rest.find(|c: char| c.is_ascii_digit())?;
    let digits: String = rest[from..].chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_names_stand_for() {
        let first = |name: &str| find(name).map(|m| m.names[0]);
        assert_eq!(first("BME280 LGA-8"), Some("BME280"));
        assert_eq!(first("AT24CS02-SSHM"), Some("24C##"));
        assert_eq!(first("24LC256-I/SN"), Some("24C##"));
        assert_eq!(first("W25Q32JVSS SOIC-8"), Some("W25Q"));
        assert_eq!(first("DS3231M"), Some("DS3231"));
        assert_eq!(first("SSD1306 OLED 0.96"), Some("SSD1306"));
        assert_eq!(first("LM7805"), None);
        assert_eq!(first("LM75BD"), Some("LM75"));
        assert_eq!(first("74HC595"), None);
        let pins = |name: &str, pin: &str| find(name).unwrap().pin(pin);
        assert_eq!(pins("W25Q32", "DO/IO1"), Some(3));
        assert_eq!(pins("W25Q32", "HOLD/RESET/IO3"), Some(5));
        assert_eq!(pins("BME280", "SDA"), Some(0));
        assert_eq!(pins("DS3231", "INT/SQW"), Some(2));
        assert_eq!(pins("SSD1306", "VCC"), None);
        assert_eq!(number_behind("AT24C512C", &["24C"]), Some(512));
    }

    #[test]
    fn turns_a_picture() {
        // 1 2 3
        // 4 5 6
        let dots = (1..=6).map(|n| [n, 0, 0]).collect();
        let screen = Screen { width: 3, height: 2, top: Edge::Top, dots };
        let read = |to| screen.turned(to).dots.iter().map(|d| d[0]).collect::<Vec<_>>();
        assert_eq!(read(Edge::Top), [1, 2, 3, 4, 5, 6]);
        assert_eq!(read(Edge::Bottom), [6, 5, 4, 3, 2, 1]);
        assert_eq!(read(Edge::Right), [4, 1, 5, 2, 6, 3]);
        assert_eq!(read(Edge::Left), [3, 6, 2, 5, 1, 4]);
    }

    #[test]
    fn every_model_can_be_made() {
        for model in MODELS.iter().copied().flatten() {
            let mut chip = (model.make)(model.names[0]);
            let mut out = Vec::new();
            chip.power(0.0, true, &mut out);
            (0..model.pins.len()).for_each(|k| chip.edge(0.0, k, true, &mut out));
            assert!(out.iter().all(|c| c.pin < model.pins.len()));
            assert!(model.numbers.iter().all(|n| n.1.len() == model.pins.len()), "{:?}", model.names);
        }
    }
}
