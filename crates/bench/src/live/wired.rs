//! Chips whose pins have names that say what they are for: drivers of motors, coils, gates and
//! lines, isolators, level shifters and switches. What each does is in `wired.txt`.

use super::logic::{Does, Unit};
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
    /// From where on it is high, if that differs from the others.
    up: Option<f64>,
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
        up: Option<f64>,
    },
    /// The milliamperes of a light.
    Lamp {
        lamp: usize,
        up: Option<f64>,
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

/// What a chip does, with the places of its pins.
#[derive(Debug)]
pub struct Fit {
    pub lacks: &'static str,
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
        self.makes.iter().any(|m| m.0 == pin)
            || self.lamps.iter().flatten().any(|p| *p == pin)
            || self.photos.iter().any(of_photo)
            || self.on.is_some_and(|(s, _)| of_span(&s))
            || self
                .pieces
                .iter()
                .any(|p| p.inputs.iter().any(of_input) || p.outputs.iter().any(of_output))
    }
}

static TABLE: LazyLock<Vec<Entry>> = LazyLock::new(|| read(include_str!("wired.txt")));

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
        Some((rest, up)) => (rest, Some(up.parse().expect("a number"))),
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

fn read(text: &str) -> Vec<Entry> {
    const PLAIN: Figures = Figures {
        up: 1.5,
        down: 1.2,
        in_parts: false,
        ohms: [40.0; 2],
        diodes: [0; 2],
        pulls: [true; 2],
        delay: 1e-8,
    };
    let mut all: Vec<Entry> = Vec::new();
    let mut now = PLAIN;
    for line in text.lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
        fn wrong<T>(line: &str) -> T {
            panic!("wired.txt: {line}")
        }
        let (word, rest) = line.split_once(' ').unwrap_or_else(|| wrong(line));
        let words: Vec<&str> = rest.split(' ').collect();
        let number = |k: usize| words[k].parse::<f64>().unwrap_or_else(|_| wrong(line));
        if word == "=" {
            let names = words.iter().map(|w| (*w).to_owned()).collect();
            all.push(Entry { names, ..Entry::default() });
            now = PLAIN;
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
            "pulls" => now.pulls = [words[0] != "down", words[0] != "up"],
            "late" => now.delay = number(0),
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

    fn input(&self, t: &Term) -> Option<Input> {
        if let Some(name) = t.lamp {
            let lamp = self.entry.lamps.iter().position(|l| l.0 == name)?;
            return Some(Input::Lamp { lamp, up: t.up, is_turned: t.turn == Turn::Yes });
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
        Some(Input::Pin { pin, against, span: self.span(&t.pin, pin)?, is_turned, up: t.up })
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

/// How much of the start of a word fits a name, with `#` for a digit.
fn fits(word: &str, name: &str) -> bool {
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

/// Whether a chip is one of these, by its names in capitals.
pub fn is_known(names: &str) -> bool {
    !entries(names).is_empty()
}

/// What a chip does, by its names and pins. The names are in capitals.
pub fn find(names: &str, legs: &[Leg]) -> Option<Fit> {
    entries(names).into_iter().find_map(|entry| {
        if entry.pins.is_some_and(|p| p != legs.len()) {
            return None;
        }
        let finder = Finder { legs, entry };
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
        if pieces.is_empty() && photos.is_empty() {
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
        let make =
            |(names, figures): &(Vec<String>, [f64; 3])| Some((finder.find(names)?, *figures));
        Some(Fit {
            lacks: &entry.lacks,
            on,
            pieces,
            ties: entry.ties.iter().filter_map(tie).collect(),
            makes: entry.makes.iter().filter_map(make).collect(),
            lamps,
            photos,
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
