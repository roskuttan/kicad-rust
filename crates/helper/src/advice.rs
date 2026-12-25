//! The parts that are missing around chips, in words that a person can act on.

use crate::around::Far;
use crate::rules::{FEEDBACKS, OUTPUTS, SWITCHES, clock_mate, short};
use crate::suggest::{Proof, Same, Suggestion, Weights, is_large};
use crate::table::Table;
use crate::view::{Kind, View};
use ecad_roles::NetKind;
use ecad_schematic::{Design, Nets, PinKind};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;

/// Everything that was learnt from finished designs.
pub struct Helper {
    pub table: Table,
    pub weights: Weights,
}

/// Where the other end of a part goes.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum End {
    Ground,
    /// The number of a pin of the chip on that supply, if it is clear which one.
    Supply(Option<String>),
    /// The number of another pin of the chip.
    Pin(String),
    /// In the way of the signal, which only the engineer can connect.
    Signal,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Advice {
    /// A place in `Design::parts`: the first unit of the chip.
    pub part: usize,
    /// The chip's reference.
    pub reference: String,
    /// The number and the name of the pin, or of the first pin on that supply.
    pub pin: String,
    pub name: String,
    pub kind: Kind,
    pub count: usize,
    pub value: Option<f64>,
    pub end: End,
    /// From 0 to 1.
    pub sure: f64,
    pub why: &'static str,
    /// The datasheet has the last word on the value.
    pub ask: bool,
    pub proof: Proof,
}

/// From here on, a part is more often there than not, and can be offered as chosen.
pub const LIKELY: f64 = 0.5;

/// From here on, a part that a rule speaks for is worth a thought: a pull-up is only needed once
/// on a bus, so many chips on it have none.
pub const WORTH: f64 = 0.25;

impl Helper {
    pub fn built_in() -> &'static Helper {
        static HELPER: OnceLock<Helper> = OnceLock::new();
        HELPER.get_or_init(|| {
            let text = include_str!("../data/around.txt");
            let (table, weights) =
                crate::text::read(text).expect("the program's own table is whole");
            Helper { table, weights }
        })
    }

    /// What is missing around the chips `among`, or around all, with the surest first. Parts
    /// that are there already are not named again.
    pub fn missing(&self, design: &Design, nets: &Nets, among: Option<&[usize]>) -> Vec<Advice> {
        let view = View::of(design, nets);
        let mut all = self.table.suggest(&view, &self.weights, 0.0);
        whole_crystals(&view, &mut all);
        all.retain(|s| s.sure >= WORTH);
        all.retain(|s| s.sure >= LIKELY || s.why.is_some());
        all.sort_by(|a, b| b.sure.total_cmp(&a.sure));
        let mut there = There::new(&view);
        let mut out: Vec<Advice> = Vec::new();
        for s in all {
            let chip = &view.chips[s.chip];
            let pin = &chip.pins[s.pin];
            // The rule names the other pin.
            if s.kind == Kind::Crystal && s.why.is_none() && clock_mate(chip, pin).is_some() {
                continue;
            }
            let on_supply = pin.net.is_some_and(|n| view.kinds[n] == NetKind::Supply);
            // One design with nothing else to back it proves nothing.
            if s.proof.of < 2 && s.why.is_none() && !on_supply {
                continue;
            }
            if pin.crossed || pin.kind == PinKind::NoConnect || !there.is_missing(&view, &s) {
                continue;
            }
            let units = &chip.units;
            if among.is_some_and(|a| !a.iter().any(|p| units.contains(p))) {
                continue;
            }
            let end = end(&view, &s);
            let (why, ask) =
                s.why.unwrap_or((reason(s.kind, &s.far, on_supply, is_large(s.value)), false));
            let new = Advice {
                part: chip.part,
                reference: chip.reference.clone(),
                pin: pin.number.clone(),
                name: pin.name.clone(),
                kind: s.kind,
                count: 1,
                value: s.value,
                end,
                sure: s.sure,
                why,
                ask: ask || (s.value.is_none() && s.kind != Kind::Diode && s.kind != Kind::Led),
                proof: s.proof,
            };
            let same = |a: &&mut Advice| {
                on_supply
                    && (a.part, &a.pin, a.kind, &a.value)
                        == (new.part, &new.pin, new.kind, &new.value)
            };
            match out.iter_mut().find(same) {
                Some(a) => a.count += 1,
                None => out.push(new),
            }
        }
        out
    }
}

/// A crystal and its two capacitors come together or not at all, so what speaks for one of them
/// speaks for all. The two capacitors have the same value: the one that more designs have.
fn whole_crystals(view: &View, all: &mut [Suggestion]) {
    let mut sets: HashMap<(usize, usize), (f64, f64)> = HashMap::new();
    let mut loads: HashMap<(usize, usize), (u32, Option<f64>)> = HashMap::new();
    let set = |s: &Suggestion| {
        let is_load = s.kind == Kind::Capacitor && s.far == Far::Ground;
        let chip = &view.chips[s.chip];
        let mate = clock_mate(chip, &chip.pins[s.pin])?;
        (s.why.is_some() && (s.kind == Kind::Crystal || is_load))
            .then_some((s.chip, s.pin.min(mate)))
    };
    for s in all.iter() {
        if let Some(key) = set(s) {
            let sum = sets.entry(key).or_default();
            *sum = (sum.0 + s.sure, sum.1 + 1.0);
            let load = loads.entry(key).or_default();
            if s.kind == Kind::Capacitor && (load.1.is_none() || s.proof.with > load.0) {
                *load = (s.proof.with, s.value);
            }
        }
    }
    for s in all.iter_mut() {
        if let Some(key) = set(s) {
            s.sure = sets[&key].0 / sets[&key].1;
            if s.kind == Kind::Capacitor {
                s.value = loads[&key].1;
            }
        }
    }
}

/// What is on the page already, so that it is not offered.
struct There {
    /// Capacitors on supplies, small and large, that no suggestion stands for yet.
    supplies: HashMap<(usize, bool), usize>,
    /// Kinds of parts between a net and ground, a supply, or another net.
    parts: HashSet<(Kind, usize, usize)>,
}

const GROUND: usize = usize::MAX;
const SUPPLY: usize = usize::MAX - 1;
const SIGNAL: usize = usize::MAX - 2;

impl There {
    fn new(view: &View) -> There {
        let mut there = There { supplies: HashMap::new(), parts: HashSet::new() };
        for s in &view.supports {
            for (near, far) in [(s.nets[0], s.nets[1]), (s.nets[1], s.nets[0])] {
                match (view.kinds[near], view.kinds[far]) {
                    (NetKind::Supply, NetKind::Ground) if s.kind == Kind::Capacitor => {
                        *there.supplies.entry((near, is_large(s.value))).or_default() += 1;
                    }
                    (NetKind::Signal, kind) => {
                        let to = match kind {
                            NetKind::Ground => GROUND,
                            NetKind::Supply => SUPPLY,
                            _ => far,
                        };
                        there.parts.insert((s.kind, near, to));
                        there.parts.insert((s.kind, near, if to < SIGNAL { SIGNAL } else { to }));
                    }
                    _ => {}
                }
            }
        }
        there
    }

    fn is_missing(&mut self, view: &View, s: &Suggestion) -> bool {
        let chip = &view.chips[s.chip];
        let pin = &chip.pins[s.pin];
        // Pins on no net at all are told apart by where they are.
        let near = pin.net.unwrap_or(view.kinds.len() + s.chip * 10_000 + s.pin);
        if view.kinds.get(near) == Some(&NetKind::Supply) {
            let left = self.supplies.entry((near, is_large(s.value))).or_default();
            let is_missing = *left == 0;
            *left = left.saturating_sub(1);
            return is_missing;
        }
        let far = match &s.far {
            Far::Ground => GROUND,
            Far::Supply => SUPPLY,
            Far::Signal => SIGNAL,
            Far::Pin(_) => match other_pin(view, s) {
                Some(p) => chip.pins[p].net.unwrap_or(view.kinds.len() + s.chip * 10_000 + p),
                None => return false,
            },
        };
        if s.kind == Kind::Resistor
            && far >= SUPPLY
            && !FEEDBACKS.contains(&short(&pin.name).as_str())
        {
            // One pull is enough, whichever way it goes.
            if [GROUND, SUPPLY].iter().any(|f| self.parts.contains(&(s.kind, near, *f))) {
                return false;
            }
        }
        if self.parts.contains(&(s.kind, near, far)) {
            return false;
        }
        self.parts.insert((s.kind, near, far));
        if far < SIGNAL {
            self.parts.insert((s.kind, far, near));
        }
        true
    }
}

fn other_pin(view: &View, s: &Suggestion) -> Option<usize> {
    let Far::Pin(name) = &s.far else { return None };
    if s.kind == Kind::Crystal {
        // Among pins that are only numbered, the name does not say which one.
        let chip = &view.chips[s.chip];
        if let Some(p) = clock_mate(chip, &chip.pins[s.pin]) {
            return Some(p);
        }
    }
    view.mate(s.chip, s.pin, name)
}

fn end(view: &View, s: &Suggestion) -> End {
    let chip = &view.chips[s.chip];
    match &s.far {
        Far::Ground => End::Ground,
        Far::Signal => End::Signal,
        Far::Pin(_) => {
            other_pin(view, s).map_or(End::Signal, |p| End::Pin(chip.pins[p].number.clone()))
        }
        Far::Supply => {
            let name = short(&chip.pins[s.pin].name);
            let is_supply = |n: &usize| view.kinds[*n] == NetKind::Supply;
            let of = |names: &[&str]| {
                let mut found =
                    chip.pins.iter().filter(|p| names.contains(&short(&p.name).as_str()));
                found.find_map(|p| p.net.filter(is_supply))
            };
            let number = |net: Option<usize>| {
                let net = net?;
                chip.pins.iter().find(|p| p.net == Some(net)).map(|p| p.number.clone())
            };
            if FEEDBACKS.contains(&name.as_str()) || SWITCHES.contains(&name.as_str()) {
                // That is what the chip makes, not what feeds it.
                return End::Supply(number(of(&OUTPUTS)));
            }
            // Signals go with the supply of the pins if the chip has one of its own for them.
            let own = of(&["VDDIO", "VIO", "VCCIO", "IOVDD", "DVDD", "VDD_IO", "VLOGIC", "OVDD"]);
            let mut most: BTreeMap<usize, usize> = BTreeMap::new();
            for n in chip.pins.iter().filter(|p| p.kind == PinKind::PowerIn).filter_map(|p| p.net) {
                if is_supply(&n) {
                    *most.entry(n).or_default() += 1;
                }
            }
            let most = most.into_iter().max_by_key(|m| (m.1, std::cmp::Reverse(m.0)));
            End::Supply(number(own.or(most.map(|m| m.0))))
        }
    }
}

/// Why a part is there, where no rule about the name of the pin says more.
fn reason(kind: Kind, far: &Far, on_supply: bool, large: bool) -> &'static str {
    match (kind, far) {
        (Kind::Capacitor, _) if on_supply && large => "a store of charge for the whole supply",
        (Kind::Capacitor, _) if on_supply => {
            "feeds the short bursts of current that the chip takes; put it right at the pin"
        }
        (Kind::Resistor, Far::Supply) => "keeps the line high while nothing drives it",
        (Kind::Resistor, Far::Ground) => {
            "keeps the line low while nothing drives it, or sets a current"
        }
        (Kind::Resistor, _) => "limits the current or softens the edges of the signal",
        (Kind::Capacitor, Far::Ground) => "takes noise off the pin",
        (Kind::Capacitor, _) => "lets changes pass and keeps steady voltages apart",
        (Kind::Inductor | Kind::Ferrite, _) => "stores energy or keeps noise back",
        (Kind::Diode, _) => "protects the pin or gives the current a way",
        (Kind::Led, _) => "shows the state of the pin",
        (Kind::Crystal, _) => "the clock of the chip",
    }
}

/// `100nF`, `4.7k`, `32.768kHz`.
pub fn text_of(kind: Kind, value: f64) -> String {
    let unit = match kind {
        Kind::Capacitor => "F",
        Kind::Inductor => "H",
        Kind::Crystal => "Hz",
        _ => "",
    };
    let steps =
        [(1e6, "M"), (1e3, "k"), (1.0, ""), (1e-3, "m"), (1e-6, "u"), (1e-9, "n"), (1e-12, "p")];
    let is_storage = matches!(kind, Kind::Capacitor | Kind::Inductor);
    let fits = |s: &&(f64, &str)| value >= s.0 * 0.9995 && !(kind == Kind::Capacitor && s.1 == "m");
    let (size, prefix) = steps.iter().find(fits).copied().unwrap_or((1.0, ""));
    let number = format!("{:.3}", value / size);
    let number = number.trim_end_matches('0').trim_end_matches('.');
    if prefix.is_empty() && !is_storage && kind != Kind::Crystal {
        format!("{number}R")
    } else {
        format!("{number}{prefix}{unit}")
    }
}

impl Advice {
    /// Whether most engineers would put it there.
    pub fn is_likely(&self) -> bool {
        self.sure >= LIKELY
    }

    pub fn value_text(&self) -> Option<String> {
        self.value.map(|v| text_of(self.kind, v))
    }

    /// Where this comes from, for people.
    pub fn source(&self) -> String {
        let Proof { with, of, on } = self.proof;
        let designs = if of == 1 { "design" } else { "designs" };
        match on {
            Same::Chip => format!("{with} of {of} open {designs} with this chip have it"),
            Same::Family => {
                format!("{with} of {of} open {designs} with a chip of this family have it")
            }
            Same::Pin => format!("{with} of {of} open {designs} with a pin of this name have it"),
            Same::Nothing => {
                "usual for such pins, but no open design with this one was counted".to_owned()
            }
        }
    }
}
