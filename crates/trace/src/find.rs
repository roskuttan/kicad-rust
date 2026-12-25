//! Which nets carry a signal, and what is on them.

use ecad_roles::NetKind;
use ecad_schematic::{Design, Item, Nets, PinKind, Power};
use std::collections::{BTreeMap, HashMap, VecDeque};

/// More nets than this are no longer one signal.
const MOST: usize = 24;

/// A pin, as places in `Design::parts` and in the pins of the library symbol.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct Pin {
    pub part: usize,
    pub pin: usize,
}

/// Pins of one part, where a signal starts or ends.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct End {
    pub reference: String,
    pub pins: Vec<Pin>,
}

/// A part in the way of the signal, such as a series resistor.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Series {
    pub near: Pin,
    pub far: Pin,
}

/// The way from one net to the next, through one part or several side by side.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Branch {
    /// A place in [`Signal::nets`].
    pub to: usize,
    pub through: Vec<Series>,
    /// Whether it is drawn elsewhere already, as the signal runs in a ring.
    pub again: bool,
}

/// A part that is not fitted, so that the signal ends there.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Gap {
    pub part: Series,
    /// A place in [`Nets::all`].
    pub to: usize,
}

/// A part from the signal to a supply or to ground.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Shunt {
    pub part: Series,
    /// A place in [`Nets::all`].
    pub to: usize,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Net {
    /// A place in [`Nets::all`].
    pub net: usize,
    pub branches: Vec<Branch>,
    pub gaps: Vec<Gap>,
    pub ends: Vec<End>,
    pub shunts: Vec<Shunt>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Signal {
    /// What drives the first net, or would most likely.
    pub source: Option<End>,
    /// In the order in which the signal reaches them.
    pub nets: Vec<Net>,
}

struct Finder<'a> {
    design: &'a Design,
    nets: &'a Nets,
    /// The net of each pin.
    net_of: HashMap<Pin, usize>,
    /// The pins of each part with all of its units, by a name that no other part has.
    pins_of: HashMap<String, Vec<Pin>>,
}

/// Follows the signal on a net in both directions.
pub fn find(design: &Design, nets: &Nets, net: usize) -> Option<Signal> {
    let f = Finder::new(design, nets);
    if !nets.all.get(net)?.members.is_empty() || f.is_supply(net) {
        return None;
    }
    let all = f.reach(net);
    // It is drawn from its source.
    let best = all
        .iter()
        .flat_map(|&n| f.ends(n).into_iter().map(move |e| (n, e)))
        .map(|(n, e)| (f.drives(&e), n, e))
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.2.reference.cmp(&a.2.reference)));
    let (first, source) = best.map_or((net, None), |(_, n, e)| (n, Some(e)));
    let order = f.reach(first);
    let place: HashMap<usize, usize> = order.iter().enumerate().map(|(i, n)| (*n, i)).collect();
    let mut drawn: HashMap<usize, usize> = HashMap::from([(0, 0)]);
    let mut out: Vec<Net> = Vec::new();
    for (i, &n) in order.iter().enumerate() {
        let mut ends = f.ends(n);
        if i == 0 {
            ends.retain(|e| Some(e) != source.as_ref());
        }
        let mut branches: BTreeMap<usize, Vec<Series>> = BTreeMap::new();
        for (s, to) in f.series(n, true) {
            // The way back to where it came from is drawn there.
            if let Some(&to) = place.get(&to).filter(|t| !out.get(**t).is_some_and(|o| leads(o, i)))
            {
                branches.entry(to).or_default().push(s);
            }
        }
        let branches = branches.into_iter().map(|(to, through)| {
            let again = drawn.contains_key(&to);
            drawn.entry(to).or_insert(i);
            Branch { to, through, again }
        });
        let gaps = f.series(n, false).into_iter().map(|(part, to)| Gap { part, to }).collect();
        out.push(Net { net: n, branches: branches.collect(), gaps, ends, shunts: f.shunts(n) });
    }
    Some(Signal { source, nets: out })
}

fn leads(net: &Net, to: usize) -> bool {
    net.branches.iter().any(|b| b.to == to)
}

impl<'a> Finder<'a> {
    fn new(design: &'a Design, nets: &'a Nets) -> Finder<'a> {
        let mut net_of = HashMap::new();
        let mut pins_of: HashMap<String, Vec<Pin>> = HashMap::new();
        for (n, net) in nets.all.iter().enumerate() {
            for (_, item) in &net.items {
                if let Item::Pin { part, pin } = *item {
                    net_of.insert(Pin { part: part as usize, pin: pin as usize }, n);
                }
            }
        }
        for (i, part) in design.parts.iter().enumerate() {
            let pins = design.pins(part).map(|p| Pin { part: i, pin: p.index });
            pins_of.entry(name_of(design, i)).or_default().extend(pins);
        }
        Finder { design, nets, net_of, pins_of }
    }

    fn pins(&self, net: usize) -> impl Iterator<Item = Pin> + '_ {
        self.nets.all[net].items.iter().filter_map(|(_, i)| match *i {
            Item::Pin { part, pin } => Some(Pin { part: part as usize, pin: pin as usize }),
            _ => None,
        })
    }

    fn is_power_symbol(&self, part: usize) -> bool {
        let part = &self.design.parts[part];
        let lib = self.design.page(part.sheet).lib(self.design.symbol(part));
        lib.is_some_and(|l| l.power != Power::No)
    }

    fn is_supply(&self, net: usize) -> bool {
        NetKind::of_name(&self.nets.all[net].name).is_some()
            || self.pins(net).any(|p| self.is_power_symbol(p.part))
    }

    /// The other pin of a part that passes a signal on.
    fn across(&self, p: Pin) -> Option<Pin> {
        let name = name_of(self.design, p.part);
        let kind = name.trim_end_matches(|c: char| !c.is_ascii_alphabetic());
        let kind = &kind[..kind.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(kind.len())];
        if !["R", "RN", "RP", "RR", "RA", "L", "FB", "F", "C", "D", "JP", "NT", "SW", "SB"]
            .contains(&kind)
        {
            return None;
        }
        let pins = &self.pins_of[&name];
        if let [a, b] = pins[..] {
            return Some(if a == p { b } else { a });
        }
        // Several resistors in one part have pins such as `R1.1` and `R1.2`.
        let label =
            |p: Pin| Some(self.design.pin(&self.design.parts[p.part], p.pin)?.name.to_owned());
        let own = label(p)?;
        let (which, end) = own.rsplit_once('.')?;
        let other = format!(
            "{which}.{}",
            match end {
                "1" => "2",
                "2" => "1",
                _ => return None,
            }
        );
        pins.iter().copied().find(|q| label(*q).as_deref() == Some(&other))
    }

    /// The parts that lead to other signals, with the nets behind them: those that are fitted, or
    /// those that are not.
    fn series(&self, net: usize, fitted: bool) -> Vec<(Series, usize)> {
        let ways = self.pins(net).filter_map(|near| {
            let far = self.across(near)?;
            let to = *self.net_of.get(&far)?;
            let dnp = self.design.symbol(&self.design.parts[near.part]).dnp;
            (to != net && !self.is_supply(to) && dnp != fitted)
                .then_some((Series { near, far }, to))
        });
        let mut all: Vec<_> = ways.filter(|w| self.nets.all[w.1].items.len() > 1).collect();
        all.sort_by_key(|w| w.0.near);
        all
    }

    fn shunts(&self, net: usize) -> Vec<Shunt> {
        let ways = self.pins(net).filter_map(|near| {
            let far = self.across(near)?;
            let to = *self.net_of.get(&far)?;
            (to != net && self.is_supply(to)).then_some(Shunt { part: Series { near, far }, to })
        });
        let mut all: Vec<_> = ways.collect();
        let ground =
            |s: &Shunt| NetKind::of_name(&self.nets.all[s.to].name) == Some(NetKind::Ground);
        all.sort_by_key(|s| (ground(s), s.part.near));
        all
    }

    /// Everything on a net that does not lead anywhere, by part.
    fn ends(&self, net: usize) -> Vec<End> {
        let mut all: BTreeMap<String, Vec<Pin>> = BTreeMap::new();
        for p in self.pins(net) {
            let passes = self.across(p).and_then(|q| self.net_of.get(&q)).is_some_and(|to| {
                *to != net && (self.is_supply(*to) || self.nets.all[*to].items.len() > 1)
            });
            if !passes && !self.is_power_symbol(p.part) {
                all.entry(name_of(self.design, p.part)).or_default().push(p);
            }
        }
        all.into_values()
            .map(|mut pins| {
                pins.sort_unstable();
                // Pins can be stacked, or drawn again with another unit.
                let mut numbers = Vec::new();
                pins.retain(|p| {
                    let number =
                        self.design.pin(&self.design.parts[p.part], p.pin).map(|p| &p.pin.number);
                    let new = !numbers.contains(&number);
                    numbers.push(number);
                    new
                });
                End { reference: self.design.parts[pins[0].part].reference.clone(), pins }
            })
            .collect()
    }

    /// How likely it is that a signal comes from here.
    fn drives(&self, e: &End) -> (u8, usize) {
        let kind = |p: &Pin| self.design.pin(&self.design.parts[p.part], p.pin).map(|p| p.kind);
        let best = e.pins.iter().filter_map(kind).map(|k| match k {
            PinKind::Output | PinKind::PowerOut => 5,
            PinKind::TriState => 4,
            PinKind::OpenCollector | PinKind::OpenEmitter => 3,
            PinKind::Bidirectional => 2,
            PinKind::Input | PinKind::PowerIn => 0,
            _ => 1,
        });
        // Of several that could, the larger one is more likely in charge.
        let size = self.pins_of.get(&name_of(self.design, e.pins[0].part)).map_or(0, Vec::len);
        (best.max().unwrap_or(0), size)
    }

    /// All nets of a signal, the nearest first.
    fn reach(&self, from: usize) -> Vec<usize> {
        let mut out = vec![from];
        let mut open = VecDeque::from([from]);
        while let Some(n) = open.pop_front() {
            for (_, to) in self.series(n, true) {
                if !out.contains(&to) && out.len() < MOST {
                    out.push(to);
                    open.push_back(to);
                }
            }
        }
        out
    }
}

/// The reference, or something else that is unique while a part has no number.
fn name_of(design: &Design, part: usize) -> String {
    let p = &design.parts[part];
    if p.reference.ends_with('?') { format!("{}{part}", p.reference) } else { p.reference.clone() }
}

/// The other net of a pair, by its name.
pub(crate) fn partner(nets: &Nets, net: usize) -> Option<usize> {
    let name = &nets.all[net].name;
    if name.starts_with("Net-(") || name.starts_with("unconnected-(") {
        return None;
    }
    let swaps =
        [("_P", "_N"), ("+", "-"), ("_DP", "_DM"), ("DP", "DM"), ("DP", "DN"), (".P", ".N")];
    let both = swaps.iter().flat_map(|&(a, b)| [(a, b), (b, a)]);
    let mut others = both.filter_map(|(a, b)| Some(format!("{}{b}", name.strip_suffix(a)?)));
    others.find_map(|o| nets.all.iter().position(|n| n.name == o))
}
