//! Chips whose pins have names that say what they are for: drivers of motors, coils, gates and
//! lines, isolators, level shifters and switches. What each does is in `wired.txt`, and in `gains.txt`
//! for those that give a voltage or current in proportion to something.

use super::Feel;
use super::formula::{self, Bit};
use super::logic::{Does, Unit};
use crate::{known, triangle};
use ecad_schematic::PinKind;
use std::sync::LazyLock;

/// A pin of a chip, as its symbol has it.
#[derive(Clone, Default, Debug)]
pub struct Leg {
    number: Option<usize>,
    /// Its name in capitals without marks, and whether it has a bar over it.
    name: String,
    is_barred: bool,
    /// Whether it is in the second half of the package.
    is_far: bool,
    /// Whether it leads anywhere.
    pub is_used: bool,
    /// Whether the symbol says that it is an input, or an output.
    pub is_input: bool,
    pub is_output: bool,
}

impl Leg {
    pub fn new(name: &str, number: &str, count: usize) -> Leg {
        // KiCad adds the number where several pins have the same name.
        let bare = name.strip_suffix(number).and_then(|n| n.strip_suffix('_'));
        let name = bare.filter(|n| !n.is_empty()).unwrap_or(name).replace("{slash}", "/");
        let is_barred = name.contains("~{") || name.starts_with(['/', '!']) || name.ends_with('#');
        let is_mark = |c: char| matches!(c, '~' | '{' | '}' | '_' | ' ' | ',' | '$' | '!' | '#');
        let name = name.trim_start_matches('/').replace(is_mark, "").to_uppercase();
        let number = number.parse::<usize>().ok();
        let is_far = number.is_some_and(|n| n > count / 2);
        Leg { number, name, is_barred, is_far, is_used: true, is_input: false, is_output: false }
    }
}

/// How an input or output is turned around.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Turn {
    No,
    Yes,
    /// If its name has a bar.
    ByBar,
    /// If its name has none.
    Unless,
}

impl Turn {
    fn holds(self, is_barred: bool) -> bool {
        match self {
            Turn::No => false,
            Turn::Yes => true,
            Turn::ByBar => is_barred,
            Turn::Unless => !is_barred,
        }
    }
}

/// The names that a pin may have, and its rail.
#[derive(Clone, Debug)]
struct Pin {
    names: Vec<String>,
    rail: Option<String>,
}

#[derive(Clone, Debug)]
struct Term {
    turn: Turn,
    pin: Pin,
    /// The pin that it is measured against, instead of ground.
    against: Option<Pin>,
    /// The level at it if the chip has no such pin, or if it leads nowhere.
    or: Option<bool>,
    /// An input that is always the same.
    is_fixed: bool,
    /// The light that it is for, instead of a pin.
    lamp: Option<char>,
    /// From where on it is high and low again, if that differs from the others.
    up: Option<Level>,
}

/// From where on an input is high and low again.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Level {
    Volts(f64, f64),
    /// As the name of the chip says.
    ByName,
}

/// A voltage that a chip gives, or a current that it lets through, by a formula.
#[derive(Debug)]
struct GiveLine {
    /// None is every amplifier of the chip that has a plus, a minus and an output.
    pin: Option<Pin>,
    formula: String,
    stage: Stage,
}

/// What the ends of names say, and the letter that stands for the number in formulas.
#[derive(Debug)]
struct By {
    letter: char,
    ends: Vec<(String, f64)>,
    /// Whether it is another chip if its name goes on in another way.
    is_must: bool,
}

/// How an output is that gives a voltage.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Stage {
    /// How near it gets to the upper and to the lower supply, in volts.
    pub above: f64,
    pub below: f64,
    /// The most that it gives, in amperes.
    pub most: f64,
    pub ohms: f64,
    /// The time after which it has followed by two thirds, in seconds.
    pub late: f64,
}

/// The transistor in an optocoupler: its light, how much of that current it lets through, collector,
/// emitter and base.
#[derive(Clone, Debug)]
struct PhotoLine {
    lamp: char,
    ratio: f64,
    pins: [Vec<String>; 3],
}

#[derive(Clone, Debug)]
struct Rail {
    name: String,
    /// The second half of the pins, for those that go by halves.
    half: Option<bool>,
    high: Vec<String>,
    low: Vec<String>,
}

/// Figures that hold for all lines behind them.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Figures {
    pub up: f64,
    pub down: f64,
    /// Whether these are parts of the supply, and not volts.
    pub in_parts: bool,
    /// What outputs resist, high and low, and the diodes in between.
    pub ohms: [f64; 2],
    pub diodes: [u8; 2],
    /// Whether outputs pull up, and whether they pull down.
    pub pulls: [bool; 2],
    pub delay: f64,
    /// The delay before outputs are true, if that differs, as those of circuits for a reset.
    pub wait: Option<f64>,
}

#[derive(Debug)]
struct Line {
    unit: Unit,
    is_across: bool,
    inputs: Vec<Term>,
    /// Ways have two ends.
    outputs: Vec<(Term, Option<Term>)>,
    figures: Figures,
}

/// A family of chips.
#[derive(Debug, Default)]
pub struct Entry {
    names: Vec<String>,
    /// How many pins it has, if there are others of that name.
    pins: Option<usize>,
    /// What isn't simulated.
    pub lacks: String,
    on: Option<(Vec<String>, f64)>,
    rails: Vec<Rail>,
    lines: Vec<Line>,
    ties: Vec<([Vec<String>; 2], f64)>,
    makes: Vec<(Vec<String>, [f64; 3])>,
    lamps: Vec<(char, [Vec<String>; 2])>,
    photos: Vec<PhotoLine>,
    gives: Vec<GiveLine>,
    /// Currents from one pin to another.
    flows: Vec<([Vec<String>; 2], String)>,
    /// Pins with a small resistor in between whose current counts.
    meters: Vec<(String, [Vec<String>; 2], f64)>,
    /// Where the diodes against the kick of coils are, if it is made for them.
    coils: Option<Vec<String>>,
    /// What the ends of names say.
    by: Vec<By>,
    feel: Option<Feel>,
}

/// A supply and a ground, by the places of the pins. Without a pin, it is the ground of the board, or
/// a chip that has no supply.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Span {
    pub high: Option<usize>,
    pub low: Option<usize>,
}

/// An input of a chip.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Input {
    Always(bool),
    /// A pin, that against which it is measured, and its rail.
    Pin {
        pin: usize,
        against: Option<usize>,
        span: Span,
        is_turned: bool,
        up: Option<[f64; 2]>,
        /// Whether that is in volts also where others are parts of the supply.
        is_volts: bool,
    },
    /// What it feels.
    Feel { up: [f64; 2], is_turned: bool },
    /// The milliamperes of a light.
    Lamp {
        lamp: usize,
        up: Option<[f64; 2]>,
        is_turned: bool,
    },
    /// Whether a rail has power.
    Rail(Span),
}

/// An output of a chip.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Output {
    None,
    Pin { pin: usize, span: Span, is_turned: bool },
    Way(usize, usize),
}

/// A part of a chip that works by itself, with its pins.
#[derive(Debug)]
pub struct Piece {
    pub unit: &'static Unit,
    pub inputs: Vec<Input>,
    pub outputs: Vec<Output>,
    pub figures: Figures,
}

/// The transistor of an optocoupler, with the places of its pins.
#[derive(Clone, Copy, Debug)]
pub struct Photo {
    pub lamp: usize,
    pub ratio: f64,
    pub collector: usize,
    pub emitter: usize,
    pub base: Option<usize>,
}

/// An output that gives a voltage above the lower end of its span.
#[derive(Clone, PartialEq, Debug)]
pub struct Give {
    pub pin: usize,
    pub span: Span,
    pub stage: Stage,
    pub formula: Vec<Bit>,
}

/// Where the diodes are that catch the kick of a coil at its outputs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Catch {
    /// In the chip, to both ends of its supply.
    Inside,
    /// In the chip, from its outputs to this pin.
    To(usize),
    /// The board has to have them.
    Outside,
}

/// What a chip does, with the places of its pins.
#[derive(Debug)]
pub struct Fit {
    pub lacks: String,
    /// The supply that it works from, its ground, and the least of it.
    pub on: Option<(Span, f64)>,
    pub pieces: Vec<Piece>,
    /// Resistors that are always there. The ground of the board is None.
    pub ties: Vec<(usize, Option<usize>, f64)>,
    /// Pins at which it makes a voltage: so many times its supply, and the most of it, in ohms.
    pub makes: Vec<(usize, [f64; 3])>,
    /// Lights inside it, anode and cathode.
    pub lamps: Vec<[usize; 2]>,
    pub photos: Vec<Photo>,
    pub gives: Vec<Give>,
    /// Currents from one pin to another.
    pub flows: Vec<([usize; 2], Vec<Bit>)>,
    /// Small resistors whose current counts.
    pub meters: Vec<([usize; 2], f64)>,
    pub feel: Option<Feel>,
    /// Whether it is made for coils and motors.
    pub coils: Option<Catch>,
}

impl Fit {
    /// Pins at which a voltage matters and not only whether it is high or low.
    pub fn is_steady(&self, pin: usize) -> bool {
        let of_input = |i: &Input| match i {
            Input::Pin { pin: p, against: Some(a), .. } => *p == pin || *a == pin,
            _ => false,
        };
        let of_span = |s: &Span| s.high == Some(pin) || s.low == Some(pin);
        let of_output = |o: &Output| match o {
            Output::Pin { span, .. } => of_span(span),
            Output::Way(a, b) => *a == pin || *b == pin,
            Output::None => false,
        };
        let of_photo = |p: &Photo| p.collector == pin || p.emitter == pin || p.base == Some(pin);
        let of_formula = |all: &[Bit]| all.iter().any(|b| matches!(b, Bit::Pin(p) | Bit::Amps(p) if *p == pin));
        self.makes.iter().any(|m| m.0 == pin)
            || self.gives.iter().any(|g| g.pin == pin || of_span(&g.span) || of_formula(&g.formula))
            || self.flows.iter().any(|(ends, f)| ends.contains(&pin) || of_formula(f))
            || self.meters.iter().any(|(ends, _)| ends.contains(&pin))
            || self.lamps.iter().flatten().any(|p| *p == pin)
            || self.photos.iter().any(of_photo)
            || self.on.is_some_and(|(s, _)| of_span(&s))
            || self
                .pieces
                .iter()
                .any(|p| p.inputs.iter().any(of_input) || p.outputs.iter().any(of_output))
    }
}

static TABLE: LazyLock<Vec<Entry>> = LazyLock::new(|| {
    let mut all = read(include_str!("wired.txt"));
    all.extend(read(include_str!("gains.txt")));
    all
});

fn names(text: &str) -> Vec<String> {
    text.split('|').map(str::to_owned).collect()
}

fn pin(text: &str) -> Pin {
    let mut rail = None;
    let names = text.split('|').map(|own| match own.split_once('@') {
        Some((name, r)) => {
            rail = Some(r.to_owned());
            name.to_owned()
        }
        None => own.to_owned(),
    });
    Pin { names: names.collect(), rail }
}

fn term(text: &str) -> Term {
    let (text, or) = match text.rsplit_once('=') {
        Some((rest, value)) => (rest, Some(value == "1")),
        None => (text, None),
    };
    let (text, up) = match text.split_once('\'') {
        Some((rest, "K")) => (rest, Some(Level::ByName)),
        Some((rest, both)) => {
            let number = |text: &str| text.parse::<f64>().expect("a number");
            let level = match both.split_once('~') {
                Some((up, down)) => Level::Volts(number(up), number(down)),
                None => Level::Volts(number(both), 0.8 * number(both)),
            };
            (rest, Some(level))
        }
        None => (text, None),
    };
    // It may stand at each of its names.
    let turn = match text.as_bytes().first() {
        Some(b'^') => Turn::Yes,
        Some(b'*') => Turn::ByBar,
        Some(b'!') => Turn::Unless,
        _ => Turn::No,
    };
    let bare = text.replace(['^', '*', '!'], "");
    let (own, against) = match bare.split_once(':') {
        Some((a, b)) => (pin(a), Some(pin(b))),
        None => (pin(&bare), None),
    };
    let is_fixed = matches!(text, "-" | "+");
    let or = if is_fixed { Some(text == "+") } else { or };
    let lamp = bare.strip_prefix('$').and_then(|n| n.chars().next());
    Term { turn, pin: own, against, or, is_fixed, lamp, up }
}

/// `#` becomes 1 to 8, and `&` A to H.
fn spread(line: &str) -> Vec<String> {
    let all = |mark: char, by: std::ops::RangeInclusive<char>| {
        by.map(|c| line.replace(mark, &c.to_string())).collect()
    };
    match (line.contains('#'), line.contains('&')) {
        (true, _) => all('#', '1'..='8'),
        (_, true) => all('&', 'A'..='H'),
        _ => vec![line.to_owned()],
    }
}

fn read(text: &'static str) -> Vec<Entry> {
    const PLAIN: Figures = Figures {
        up: 1.5,
        down: 1.2,
        in_parts: false,
        ohms: [40.0; 2],
        diodes: [0; 2],
        pulls: [true; 2],
        delay: 1e-8,
        wait: None,
    };
    const STAGE: Stage = Stage { above: 0.05, below: 0.02, most: 0.01, ohms: 10.0, late: 1e-6 };
    let mut all: Vec<Entry> = Vec::new();
    let (mut now, mut stage) = (PLAIN, STAGE);
    for line in text.lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
        fn wrong<T>(line: &str) -> T {
            panic!("wired.txt or gains.txt: {line}")
        }
        let (word, rest) = line.split_once(' ').unwrap_or_else(|| wrong(line));
        let words: Vec<&str> = rest.split(' ').collect();
        let number = |k: usize| words[k].parse::<f64>().unwrap_or_else(|_| wrong(line));
        if word == "=" {
            let names = words.iter().map(|w| (*w).to_owned()).collect();
            all.push(Entry { names, ..Entry::default() });
            (now, stage) = (PLAIN, STAGE);
            continue;
        }
        let own = all.last_mut().unwrap_or_else(|| wrong(line));
        let rail = |half| Rail {
            name: words[0].to_owned(),
            half,
            high: names(words[1]),
            low: names(words[2]),
        };
        match word {
            "~" => own.lacks = rest.to_owned(),
            "pins" => own.pins = Some(number(0) as usize),
            "lamp" => {
                let name = words[0].chars().next().unwrap_or_else(|| wrong(line));
                own.lamps.push((name, [names(words[1]), names(words[2])]));
            }
            "photo" => {
                let lamp = words[0].chars().next().unwrap_or_else(|| wrong(line));
                let pin = |k: usize| words.get(k).map(|w| names(w)).unwrap_or_default();
                own.photos.push(PhotoLine {
                    lamp,
                    ratio: number(1) / 100.0,
                    pins: [pin(2), pin(3), pin(4)],
                });
            }
            "on" => own.on = Some((names(words[0]), number(1))),
            "rail" => own.rails.push(rail(None)),
            "half" => own.rails.push(rail(Some(words[0] == "2"))),
            "in" => {
                (now.up, now.down) = (number(0), number(1));
                now.in_parts = words.get(2) == Some(&"part");
            }
            "out" => {
                now.ohms = [number(0), number(1)];
                now.diodes = [2, 3].map(|k| if words.len() > k { number(k) as u8 } else { 0 });
            }
            "coils" => own.coils = Some(names(words[0])),
            "pulls" => now.pulls = [words[0] != "down", words[0] != "up"],
            "late" => {
                now.delay = number(0);
                now.wait = (words.len() > 1).then(|| number(1));
                stage.late = number(0);
            }
            "stage" => {
                (stage.above, stage.below) = (number(0), number(1));
                (stage.most, stage.ohms) = (number(2) * 1e-3, number(3));
            }
            "by" | "must" => {
                let words = &words[usize::from(word == "must")..];
                // An odd number of words begins with the letter.
                let (letter, words) = words.split_at(words.len() % 2);
                let letter = letter.first().and_then(|l| l.chars().next()).unwrap_or('K');
                let pairs = words.chunks(2).map(|p| Some((p[0].to_owned(), p[1].parse().ok()?)));
                let ends = pairs.collect::<Option<_>>().unwrap_or_else(|| wrong(line));
                own.by.push(By { letter, ends, is_must: word == "must" });
            }
            "feel" => {
                let [least, most, value] = [2, 3, 4].map(number);
                own.feel = Some(Feel { name: words[0], unit: words[1], least, most, value });
            }
            "meter" => {
                own.meters.push((words[0].to_owned(), [names(words[1]), names(words[2])], number(3)));
            }
            "each" => own.gives.push(GiveLine { pin: None, formula: rest.to_owned(), stage }),
            "gives" => {
                for one in spread(rest) {
                    let (own_pin, formula) = one.split_once(' ').unwrap_or_else(|| wrong(line));
                    own.gives.push(GiveLine { pin: Some(pin(own_pin)), formula: formula.to_owned(), stage });
                }
            }
            "flow" => {
                for one in spread(rest) {
                    let parts: Vec<&str> = one.splitn(3, ' ').collect();
                    let [from, to, formula] = parts[..] else { wrong(line) };
                    own.flows.push(([names(from), names(to)], formula.to_owned()));
                }
            }
            "tie" => {
                for one in spread(rest) {
                    let ends: Vec<&str> = one.split(' ').collect();
                    own.ties.push(([names(ends[0]), names(ends[1])], number(2)));
                }
            }
            "make" => own.makes.push((names(words[0]), [number(1), number(2), number(3)])),
            _ => {
                let is_across = word == "across";
                let (does, is_steady, is_open) = match is_across {
                    true => (Does::Across, false, false),
                    false => Does::read(word).unwrap_or_else(|| wrong(line)),
                };
                for one in spread(rest) {
                    // A line without a direction goes both ways, and the symbol tells which.
                    let both = [one.replace('~', ">"), {
                        let (a, b) = one.split_once('~').unwrap_or(("", ""));
                        format!("{b}>{a}")
                    }];
                    let both = if is_across && one.contains('~') { &both[..] } else { &[one][..] };
                    for one in both {
                        let (inputs, outputs) = one.split_once('>').unwrap_or_else(|| wrong(line));
                        let inputs = inputs.split(',').map(term).collect();
                        let outputs = outputs.split(',').map(|o| match o.split_once('~') {
                            Some((a, b)) => (term(a), Some(term(b))),
                            None => (term(o), None),
                        });
                        let unit = Unit {
                            does,
                            inputs: Vec::new(),
                            outputs: vec![
                                super::logic::Out::Pin(super::logic::Pin::Always(false));
                                outputs.clone().count()
                            ],
                            is_steady,
                            is_open,
                        };
                        let outputs = outputs.collect();
                        own.lines.push(Line { unit, is_across, inputs, outputs, figures: now });
                    }
                }
            }
        }
    }
    all
}

/// Where the pins of a chip are.
struct Finder<'a> {
    legs: &'a [Leg],
    entry: &'static Entry,
    /// What its name says, by the letters for it.
    by: Vec<(char, f64)>,
}

impl Finder<'_> {
    /// The first pin with one of these names that leads somewhere, or else the first at all.
    fn find(&self, names: &[String]) -> Option<usize> {
        self.look(names, |_| true)
    }

    fn look(&self, names: &[String], fits: impl Fn(&Leg) -> bool) -> Option<usize> {
        names.iter().find_map(|name| {
            // By its number, also counted from the last one.
            if let Some(number) = name.strip_prefix('%') {
                let at = number.parse::<i32>().ok()?;
                let half = self.legs.len() / 2;
                let last = self.legs.iter().filter_map(|l| l.number).max()?;
                let number = match at {
                    0.. => at as usize,
                    _ => {
                        (last + 1).checked_sub(at.unsigned_abs() as usize).filter(|n| *n > half)?
                    }
                };
                return self.legs.iter().position(|l| l.number == Some(number));
            }
            // Another one of the same name.
            if let Some((name, nth)) = name.split_once(';') {
                let nth: usize = nth.parse().ok()?;
                return (0..self.legs.len()).filter(|k| self.legs[*k].name == name).nth(nth - 1);
            }
            let whole = |l: &Leg| l.name == *name;
            let part = |l: &Leg| l.name.split('/').any(|p| p == name);
            let all = |is: &dyn Fn(&Leg) -> bool| {
                let own = || self.legs.iter().enumerate().filter(|(_, l)| fits(l) && is(l));
                own().find(|(_, l)| l.is_used).or_else(|| own().next()).map(|l| l.0)
            };
            all(&whole).or_else(|| all(&part))
        })
    }

    fn span(&self, pin: &Pin, at: usize) -> Option<Span> {
        let rails = &self.entry.rails;
        let is_far = self.legs[at].is_far;
        let rail = match pin.rail.as_deref() {
            Some("half") => rails.iter().find(|r| r.half == Some(is_far)),
            Some(name) => rails.iter().find(|r| r.name == name),
            None => rails.first(),
        };
        let Some(rail) = rail else {
            // Those with a single supply needn't name it.
            let high = self.entry.on.as_ref().and_then(|on| self.find(&on.0));
            return Some(Span { high, low: None });
        };
        Some(Span { high: Some(self.find(&rail.high)?), low: self.find(&rail.low) })
    }

    fn level(&self, own: Level) -> Option<[f64; 2]> {
        Some(match own {
            Level::Volts(up, down) => [up, down],
            Level::ByName => {
                let up = self.by.iter().find(|b| b.0 == 'K')?.1;
                [up, 0.985 * up]
            }
        })
    }

    /// A formula with the places of its pins. `own` are the plus and the minus of an amplifier.
    fn formula(&self, text: &str, own: Option<[usize; 2]>) -> Option<Vec<Bit>> {
        let pin = |name: &str| match (own, name) {
            (Some(p), "+") => Some(p[0]),
            (Some(p), "-") => Some(p[1]),
            _ => self.find(&names(name)),
        };
        let meter = |name: &str| self.meters().position(|m| m.0 == name);
        let is_used = |k: usize| self.legs[k].is_used;
        formula::read(text, &formula::Places { by: &self.by, is_used: &is_used, pin: &pin, meter: &meter })
    }

    /// Those meters that lead somewhere.
    fn meters(&self) -> impl Iterator<Item = (&'static str, [usize; 2], f64)> {
        self.entry.meters.iter().filter_map(|(name, ends, ohms)| {
            let ends = [self.find(&ends[0])?, self.find(&ends[1])?];
            ends.iter().all(|e| self.legs[*e].is_used).then_some((&**name, ends, *ohms))
        })
    }

    fn gives(&self) -> Vec<Give> {
        let mut all = Vec::new();
        for line in &self.entry.gives {
            let mut add = |pin: Option<usize>, own, rail: &Pin| {
                let pin = pin?;
                let (span, stage) = (self.span(rail, pin)?, line.stage);
                all.push(Give { pin, span, stage, formula: self.formula(&line.formula, own)? });
                Some(())
            };
            let plain = Pin { names: Vec::new(), rail: None };
            match &line.pin {
                Some(pin) => {
                    add(self.find(&pin.names), None, pin);
                }
                None => {
                    let pin = |(k, l): (usize, &Leg)| triangle::Pin {
                        number: l.number.unwrap_or(k + 1).to_string(),
                        name: l.name.clone(),
                        kind: Some(if l.is_output { PinKind::Output } else { PinKind::Passive }),
                        is_used: l.is_used,
                    };
                    let pins: Vec<_> = self.legs.iter().enumerate().map(pin).collect();
                    for [plus, minus, output] in triangle::places(&pins, true).unwrap_or_default() {
                        add(Some(output), Some([plus, minus]), &plain);
                    }
                }
            }
        }
        // Those at which nobody looks needn't be there.
        let is_seen = |g: &Give| {
            let by = |b: &Bit| matches!(b, Bit::Pin(p) | Bit::Amps(p) if *p == g.pin);
            self.legs[g.pin].is_used || all.iter().any(|o| o.formula.iter().any(by))
        };
        all.iter().filter(|g| is_seen(g)).cloned().collect()
    }

    fn input(&self, t: &Term) -> Option<Input> {
        let up = match t.up {
            Some(level) => Some(self.level(level)?),
            None => None,
        };
        if t.lamp == Some('T') {
            return Some(Input::Feel { up: up?, is_turned: t.turn == Turn::Yes });
        }
        if let Some(name) = t.lamp {
            let lamp = self.entry.lamps.iter().position(|l| l.0 == name)?;
            return Some(Input::Lamp { lamp, up, is_turned: t.turn == Turn::Yes });
        }
        let found = if t.is_fixed { None } else { self.find(&t.pin.names) };
        let Some(pin) = found.filter(|p| self.legs[*p].is_used || t.or.is_none()) else {
            return t.or.map(|is_high| Input::Always(is_high != t.turn.holds(false)));
        };
        let is_turned = t.turn.holds(self.legs[pin].is_barred);
        let against = match &t.against {
            Some(other) => Some(self.find(&other.names)?),
            None => None,
        };
        Some(Input::Pin { pin, against, span: self.span(&t.pin, pin)?, is_turned, up, is_volts: t.up == Some(Level::ByName) })
    }

    fn output(&self, t: &Term) -> Option<Output> {
        let pin = self.find(&t.pin.names)?;
        let is_turned = t.turn.holds(self.legs[pin].is_barred);
        Some(Output::Pin { pin, span: self.span(&t.pin, pin)?, is_turned })
    }

    fn piece(&self, line: &'static Line) -> Option<Piece> {
        let mut inputs = line.inputs.iter().map(|t| self.input(t)).collect::<Option<Vec<_>>>()?;
        let outputs: Vec<Output> = line
            .outputs
            .iter()
            .map(|(a, b)| match b {
                Some(b) => {
                    let ends = [a, b].map(|t| self.find(&t.pin.names));
                    let [Some(a), Some(b)] = ends else { return Output::None };
                    Output::Way(a, b)
                }
                None => self.output(a).unwrap_or(Output::None),
            })
            .collect();
        if outputs.iter().all(|o| *o == Output::None) {
            return None;
        }
        if line.is_across {
            let Input::Pin { pin: from, span, .. } = inputs[0] else { return None };
            let Output::Pin { pin: to, .. } = outputs[0] else { return None };
            // The same names stand on both sides of some, and only the symbol knows the way.
            let (a, b) = (&self.legs[from], &self.legs[to]);
            if a.is_far == b.is_far || a.is_output || b.is_input {
                return None;
            }
            inputs.insert(0, Input::Rail(span));
        }
        Some(Piece { unit: &line.unit, inputs, outputs, figures: line.figures })
    }
}

/// Whether the start of a word fits a name, with `#` for a digit. No other digit follows a `$`.
fn fits(word: &str, name: &str) -> bool {
    if let Some(name) = name.strip_suffix('$') {
        return fits(word, name) && !word.as_bytes().get(name.len()).is_some_and(u8::is_ascii_digit);
    }
    word.len() >= name.len()
        && word.bytes().zip(name.bytes()).all(|(w, n)| n == w || n == b'#' && w.is_ascii_digit())
}

fn entries(names: &str) -> Vec<&'static Entry> {
    let is_edge = |c: char| c.is_whitespace() || matches!(c, '_' | '/' | '(' | ')' | ',');
    for word in names.split(is_edge).filter(|w| w.len() > 2) {
        let long = |e: &Entry| {
            e.names.iter().filter(|n| fits(word, n)).map(String::len).max().unwrap_or(0)
        };
        let best = TABLE.iter().map(long).max().unwrap_or(0);
        if best > 0 {
            return TABLE.iter().filter(|e| long(e) == best).collect();
        }
    }
    Vec::new()
}

/// What the end of a name says, behind the start that tells the family: what comes first there, and
/// of several such the longest.
fn told(names: &str, entry: &Entry, by: &By) -> Option<f64> {
    let is_edge = |c: char| c.is_whitespace() || matches!(c, '/' | '(' | ')' | ',');
    let bare = |n: &str| n.trim_end_matches('$').len();
    let long = |w: &str| entry.names.iter().filter(|n| fits(w, n)).map(|n| bare(n)).max();
    // Words also begin behind a `_`, but go on there.
    let words = names.split(is_edge).flat_map(|w| {
        std::iter::once(w).chain(w.match_indices('_').map(|(i, _)| &w[i + 1..]))
    });
    let (word, long) = words.into_iter().find_map(|w| Some((w, long(w)?)))?;
    let end = &word[long..];
    let places = by.ends.iter().filter_map(|(name, value)| match &**name {
        // The volts that it gives, as at the end of the name of a regulator.
        "VOLTS" => Some((usize::MAX, 0, known::fixed_volts(names)?)),
        // Two digits are tenths of a volt.
        "##" => {
            let is_two = |i: &usize| end.as_bytes()[*i..].iter().take(2).filter(|b| b.is_ascii_digit()).count() == 2;
            let at = (0..end.len()).find(is_two)?;
            Some((at, 2, value * end[at..at + 2].parse::<f64>().ok()?))
        }
        _ => Some((end.find(&**name)?, name.len(), *value)),
    });
    let places = places.filter(|p| p.0 == 0 || !by.is_must);
    places.min_by_key(|p| (p.0, usize::MAX - p.1)).map(|p| p.2)
}

/// Whether a chip is one of these, by its names in capitals.
pub fn is_known(names: &str) -> bool {
    let fits = |e: &&Entry| e.by.iter().all(|own| !own.is_must || told(names, e, own).is_some());
    entries(names).iter().any(fits)
}

/// What a chip does, by its names and pins. The names are in capitals.
pub fn find(names: &str, legs: &[Leg]) -> Option<Fit> {
    entries(names).into_iter().find_map(|entry| {
        if entry.pins.is_some_and(|p| p != legs.len()) {
            return None;
        }
        let mut lacks = entry.lacks.clone();
        let mut by = Vec::new();
        for own in &entry.by {
            if let Some(number) = told(names, entry, own) {
                by.push((own.letter, number));
                continue;
            }
            if own.is_must {
                return None;
            }
            // The usual one is as good a guess as any, if that is said.
            let usual = own.ends.iter().find(|b| b.0 != "VOLTS" && b.0 != "##")?.1;
            by.push((own.letter, usual));
            let is_level = |t: &Term| t.up == Some(Level::ByName);
            let what = match entry.lines.iter().flat_map(|l| &l.inputs).any(is_level) {
                true => format!("its name doesn't tell at how much it switches, {usual} V is a guess"),
                false => format!("its name doesn't tell which kind it is, {usual} is a guess"),
            };
            lacks = if lacks.is_empty() { what } else { format!("{lacks}, {what}") };
        }
        let finder = Finder { legs, entry, by };
        let on = match &entry.on {
            Some((high, least)) => {
                let high = Some(finder.find(high)?);
                let low = entry.rails.iter().filter(|r| r.half != Some(false));
                let low = low.map(|r| &r.low).next().and_then(|l| finder.find(l));
                Some((Span { high, low }, *least))
            }
            None => None,
        };
        let pieces: Vec<Piece> = entry.lines.iter().filter_map(|l| finder.piece(l)).collect();
        // An output that two lines would drive belongs to the first of them, unless one pulls up
        // and the other down.
        let mut taken: Vec<(usize, [bool; 2])> = Vec::new();
        let pieces: Vec<Piece> = pieces
            .into_iter()
            .filter(|p| {
                let own: Vec<_> = p
                    .outputs
                    .iter()
                    .filter_map(|o| match o {
                        Output::Pin { pin, .. } => Some((*pin, p.figures.pulls)),
                        _ => None,
                    })
                    .collect();
                let is_free = own.iter().all(|(pin, pulls)| {
                    !taken.iter().any(|t| t.0 == *pin && (t.1[0] && pulls[0] || t.1[1] && pulls[1]))
                });
                if is_free {
                    taken.extend(own);
                }
                is_free
            })
            .collect();
        let photo = |p: &PhotoLine| {
            let lamp = entry.lamps.iter().position(|l| l.0 == p.lamp)?;
            let [collector, emitter, base] = &p.pins;
            let (collector, emitter) = (finder.find(collector)?, finder.find(emitter)?);
            Some(Photo { lamp, ratio: p.ratio, collector, emitter, base: finder.find(base) })
        };
        let mut photos: Vec<Photo> = entry.photos.iter().filter_map(photo).collect();
        let gives = finder.gives();
        let flow = |(ends, text): &([Vec<String>; 2], String)| {
            Some(([finder.find(&ends[0])?, finder.find(&ends[1])?], finder.formula(text, None)?))
        };
        let flows: Vec<_> = entry.flows.iter().filter_map(flow).collect();
        if pieces.is_empty() && photos.is_empty() && gives.is_empty() && flows.is_empty() {
            return None;
        }
        // Lights for which there is nothing to do aren't there.
        let mut pieces = pieces;
        let mut lamps = Vec::new();
        for (k, (_, ends)) in entry.lamps.iter().enumerate() {
            let mut users: Vec<&mut usize> = photos.iter_mut().map(|p| &mut p.lamp).collect();
            for input in pieces.iter_mut().flat_map(|p| &mut p.inputs) {
                if let Input::Lamp { lamp, .. } = input {
                    users.push(lamp);
                }
            }
            let mut users: Vec<&mut usize> = users.into_iter().filter(|l| **l == k).collect();
            if !users.is_empty() {
                users.iter_mut().for_each(|l| **l = lamps.len());
                lamps.push([finder.find(&ends[0])?, finder.find(&ends[1])?]);
            }
        }
        let tie = |(ends, ohms): &([Vec<String>; 2], f64)| {
            let far = finder.find(&ends[1]);
            let is_ground = ends[1].iter().any(|n| n.starts_with("GND"));
            (far.is_some() || is_ground).then_some((finder.find(&ends[0])?, far, *ohms))
        };
        let catch = |all: &Vec<String>| match &*all[0] {
            "in" => Catch::Inside,
            "out" => Catch::Outside,
            _ => finder.find(all).map_or(Catch::Outside, Catch::To),
        };
        let make =
            |(names, figures): &(Vec<String>, [f64; 3])| Some((finder.find(names)?, *figures));
        Some(Fit {
            lacks,
            on,
            pieces,
            ties: entry.ties.iter().filter_map(tie).collect(),
            makes: entry.makes.iter().filter_map(make).collect(),
            lamps,
            photos,
            gives,
            flows,
            meters: finder.meters().map(|(_, ends, ohms)| (ends, ohms)).collect(),
            feel: entry.feel,
            coils: entry.coils.as_ref().map(catch),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::super::logic::Memory;
    use super::*;

    /// Every line has as many inputs and outputs as its work needs.
    #[test]
    fn the_table_is_sound() {
        for entry in TABLE.iter() {
            for line in &entry.lines {
                let count = line.inputs.len() + usize::from(line.is_across);
                let mut memory = Memory::default();
                for all in [vec![false; count], vec![true; count]] {
                    let out = line.unit.react(&all, &mut memory);
                    assert_eq!(
                        out.len(),
                        line.outputs.len(),
                        "{:?} {:?}",
                        entry.names,
                        line.outputs
                    );
                }
                for term in &line.inputs {
                    let is_there = |l: char| entry.lamps.iter().any(|own| own.0 == l);
                    let is_there = |l: char| l == 'T' && entry.feel.is_some() || is_there(l);
                    assert!(term.lamp.is_none_or(is_there), "{:?} {term:?}", entry.names);
                }
            }
            for rail in
                entry.lines.iter().flat_map(|l| &l.outputs).filter_map(|o| o.0.pin.rail.as_ref())
            {
                let is_there = |r: &Rail| r.name == *rail || rail == "half" && r.half.is_some();
                assert!(entry.rails.iter().any(is_there), "{:?} has no {rail}", entry.names);
            }
        }
    }

    #[test]
    fn a_pin_is_found_by_any_of_its_names() {
        let legs = |all: &[(&str, &str)]| -> Vec<Leg> {
            all.iter().map(|(number, name)| Leg::new(name, number, all.len())).collect()
        };
        let max485 = legs(&[
            ("1", "RO"),
            ("2", "~{RE}"),
            ("3", "DE"),
            ("4", "DI"),
            ("5", "GND"),
            ("6", "A"),
            ("7", "B"),
            ("8", "VCC"),
        ]);
        let fit = find("MAX485ESA", &max485).unwrap();
        assert_eq!(
            (fit.pieces.len(), fit.on.unwrap().0),
            (3, Span { high: Some(7), low: Some(4) })
        );
        // The pins of an optocoupler have only numbers.
        let bare = legs(&[("1", ""), ("2", ""), ("3", ""), ("4", "")]);
        let fit = find("PC817", &bare).unwrap();
        let [photo] = fit.photos[..] else { panic!("{:?}", fit.photos) };
        assert_eq!((fit.lamps, photo.collector, photo.emitter), (vec![[0, 1]], 3, 2));
        assert!(find("LM358", &max485).is_none());
    }
}
