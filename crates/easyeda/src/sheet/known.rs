//! Finds the symbols of a design. Its parts have copies of them, turned and mirrored as they are
//! on the sheet, which are put back into the one they come from.

use super::part::{Body, Drawn};
use crate::record::FAR;
use ecad_geom::{Nm, Pt, pt};
use ecad_import::Symbols;
use ecad_import::schematic::{
    Field, Mirror, Pin, Power, Shape, Symbol, SymbolItem, SymbolThing, TextStyle, Turn,
};
use std::collections::{BTreeMap, HashMap};

/// Pins usually are on such steps.
const GRID: Nm = 1_270_000;
/// Copies of a symbol differ by this, because the file has few digits.
const NEAR: Nm = 12_000;
/// Wires find a pin that is this near.
const NEAR_PIN: Nm = 900;

/// Where a copy of a symbol is.
#[derive(Clone, Copy, Debug)]
pub struct Placed {
    pub symbol: usize,
    pub unit: u32,
    pub at: Pt,
    pub turn: Turn,
}

struct Known {
    /// The drawing of each unit that is on a sheet.
    units: BTreeMap<u32, Body>,
    symbol: Symbol,
}

/// All symbols of a design.
#[derive(Default)]
pub struct Library {
    all: Vec<Known>,
    /// By the name, whether it has several units, and whether it names a net.
    by_name: HashMap<(String, bool, bool), Vec<usize>>,
}

/// All ways a part can be turned, those that are not mirrored first.
fn turns(first: Turn) -> impl Iterator<Item = Turn> {
    let all = [None, Some(Mirror::LeftRight)];
    let all = all.into_iter().flat_map(|m| [0, 90, 180, 270].map(|a| Turn::new(a, m)));
    std::iter::once(first).chain(all.filter(move |t| *t != first))
}

fn is_near(a: Pt, b: Pt, by: Nm) -> bool {
    (a.x - b.x).abs() <= by && (a.y - b.y).abs() <= by
}

fn same_shape(a: &Shape, b: &Shape) -> bool {
    let near = |a: &Pt, b: &Pt| is_near(*a, *b, NEAR);
    match (a, b) {
        (Shape::Lines(a), Shape::Lines(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| near(a, b))
        }
        (Shape::Rect { a, b, radius }, Shape::Rect { a: c, b: d, radius: other }) => {
            near(a, c) && near(b, d) && (radius - other).abs() <= NEAR
        }
        (Shape::Circle { center, radius }, Shape::Circle { center: c, radius: r }) => {
            near(center, c) && (radius - r).abs() <= NEAR
        }
        (
            Shape::Arc { start, mid, end },
            Shape::Arc { start: other_start, mid: other_mid, end: other_end },
        ) => {
            // The ends of a mirrored one can be the other way around, and the middle depends on
            // digits that are not in the file.
            let ends = (near(start, other_start) && near(end, other_end))
                || (near(start, other_end) && near(end, other_start));
            ends && is_near(*mid, *other_mid, NEAR * 5)
        }
        (Shape::Bezier(a), Shape::Bezier(b)) => a.iter().zip(b).all(|(a, b)| near(a, b)),
        _ => false,
    }
}

fn same_pin(a: &Pin, b: &Pin) -> bool {
    let rest = |p: &Pin| Pin { at: Pt::default(), length: 0, ..p.clone() };
    is_near(a.at, b.at, NEAR_PIN) && (a.length - b.length).abs() <= NEAR && rest(a) == rest(b)
}

impl Body {
    /// The same in the frame of the symbol, if it is turned like this and at this place.
    pub fn seen_from(&self, at: Pt, turn: Turn) -> Body {
        let back = turn.back();
        let place = |p: Pt| back.apply(p - at);
        let mut out = self.clone();
        for p in &mut out.pins {
            (p.at, p.way) = (place(p.at), p.way.turned(back));
        }
        for f in &mut out.figures {
            f.shape.map(place);
            if let Shape::Rect { a, b, .. } = &mut f.shape {
                (*a, *b) = (pt(a.x.min(b.x), a.y.min(b.y)), pt(a.x.max(b.x), a.y.max(b.y)));
            }
        }
        for t in &mut out.texts {
            *t = std::mem::take(t).centered();
            t.at = place(t.at);
            (t.vertical, t.style) = t.style.before_in_symbol(turn, t.vertical);
        }
        out
    }

    /// Whether they are copies of the same symbol. Where its texts are does not matter.
    fn is_like(&self, other: &Body) -> bool {
        let count = |b: &Body| (b.pins.len(), b.figures.len(), b.texts.len());
        count(self) == count(other)
            && self.pins.iter().zip(&other.pins).all(|(a, b)| same_pin(a, b))
            && self.figures.iter().zip(&other.figures).all(|(a, b)| {
                a.pen == b.pen && a.paint == b.paint && same_shape(&a.shape, &b.shape)
            })
            && self.texts.iter().zip(&other.texts).all(|(a, b)| a.text == b.text)
    }
}

/// Where a copy of a symbol is, and how it is turned. `None` if it is not one.
fn find(drawn: &Drawn, symbol: &Body) -> Option<(Pt, Turn)> {
    if drawn.body.pins.len() != symbol.pins.len() {
        return None;
    }
    turns(drawn.turn).find_map(|turn| {
        let at = match (drawn.body.pins.first(), symbol.pins.first()) {
            (Some(p), Some(s)) => p.at - turn.apply(s.at),
            _ => drawn.at,
        };
        let far = |v: Nm| !(FAR.0..=FAR.1).contains(&f64::from(v));
        if far(at.x) || far(at.y) {
            return None;
        }
        drawn.body.seen_from(at, turn).is_like(symbol).then_some((at, turn))
    })
}

/// The middle of a new symbol, from which its pins are on the usual steps.
fn middle(d: &Drawn) -> Pt {
    let Some(pin) = d.body.pins.first() else { return d.at };
    let by = pin.at - d.at;
    let rest = |v: Nm| v - (f64::from(v) / f64::from(GRID)).round() as Nm * GRID;
    d.at + pt(rest(by.x), rest(by.y))
}

impl Library {
    /// Places the units of a part. `power` says that they name a net.
    pub fn place(&mut self, units: &[(u32, &Drawn)], power: bool) -> Vec<Placed> {
        let Some((first, drawn)) = units.first() else { return Vec::new() };
        let several = units.len() > 1 || *first > 1;
        let mut name = drawn.name.as_str();
        if several {
            name = name.strip_suffix(&format!(".{first}")).unwrap_or(name);
        }
        let key = (name.to_lowercase(), several, power);
        for i in self.by_name.get(&key).into_iter().flatten() {
            let known = &mut self.all[*i];
            // Units that no part before had are new, not different.
            let found: Vec<Option<(Pt, Turn)>> = units
                .iter()
                .map(|(unit, d)| match known.units.get(unit) {
                    Some(body) => find(d, body),
                    None => Some((middle(d), d.turn)),
                })
                .collect();
            if found.iter().any(Option::is_none) {
                continue;
            }
            for ((unit, d), (at, turn)) in units.iter().zip(found.iter().flatten()) {
                known.units.entry(*unit).or_insert_with(|| d.body.seen_from(*at, *turn));
            }
            let place = |((unit, _), (at, turn)): (&(u32, &Drawn), (Pt, Turn))| Placed {
                symbol: *i,
                unit: *unit,
                at,
                turn,
            };
            return units.iter().zip(found.into_iter().flatten()).map(place).collect();
        }
        let index = self.all.len();
        self.by_name.entry(key).or_default().push(index);
        let mut out = Vec::new();
        let mut known = BTreeMap::new();
        for (unit, d) in units {
            let (at, turn) = (middle(d), d.turn);
            known.insert(*unit, d.body.seen_from(at, turn));
            out.push(Placed { symbol: index, unit: *unit, at, turn });
        }
        let symbol = symbol(name, drawn, out[0], power);
        self.all.push(Known { units: known, symbol });
        out
    }

    /// The symbols, and the number of each one that was placed.
    pub fn finish(self) -> (Symbols, Vec<usize>) {
        let mut symbols = Symbols::default();
        let numbers = self.all.into_iter().map(|known| {
            let mut s = known.symbol;
            s.units = known.units.keys().copied().max().unwrap_or(1);
            for (unit, body) in known.units {
                let mut add = |thing| s.items.push(SymbolItem { unit, style: 1, thing });
                body.figures.into_iter().for_each(|f| add(SymbolThing::Figure(f)));
                body.texts.into_iter().for_each(|t| add(SymbolThing::Text(t)));
                body.pins.into_iter().for_each(|p| add(SymbolThing::Pin(p)));
            }
            s.hide_together();
            symbols.add(s)
        });
        let numbers = numbers.collect();
        (symbols, numbers)
    }
}

/// A field that nobody sees.
pub fn hidden(name: &str, value: impl Into<String>, at: Pt) -> Field {
    Field { name: name.to_owned(), value: value.into(), at, hidden: true, ..Field::default() }
}

/// A symbol without its drawing. Its values are where this part has them.
fn symbol(name: &str, d: &Drawn, placed: Placed, power: bool) -> Symbol {
    let own = |name: &str, value: &str, words: &super::look::Words| {
        let t = &words.text;
        let (vertical, style): (bool, TextStyle) = t.style.before(placed.turn, t.vertical);
        let at = placed.turn.back().apply(t.at - placed.at);
        let hidden = !words.visible;
        Field {
            name: name.to_owned(),
            value: value.to_owned(),
            at,
            vertical,
            style,
            hidden,
            show_name: false,
        }
    };
    let zero = Pt::default();
    let mut out = Symbol {
        name: name.to_owned(),
        units: 1,
        fields: vec![
            own("Reference", &d.prefix, &d.reference),
            own("Value", name, &d.value),
            hidden("Footprint", "", zero),
            hidden("Datasheet", "", zero),
            hidden("Description", "", zero),
        ],
        ..Symbol::default()
    };
    if power {
        out.description = format!("Power symbol for the net {name}");
        out.fields[0] = hidden("Reference", "#PWR", zero);
        out.fields[4].value.clone_from(&out.description);
        out.power = Power::Global;
        out.keywords = "power-flag".to_owned();
        (out.names_hidden, out.numbers_hidden) = (true, true);
        out.name_offset = Some(0);
    }
    out
}
