//! Leads from a board to its schematic and back: what is selected on one, looked up on the other.

use crate::document::{Document, Goal, Target};
use crate::pages::{Owner, Pages, What};
use ecad_board::Board;
use ecad_scene::Source;
use ecad_schematic::{Design, PlacedPin, Power};
use std::collections::HashMap;

/// The parts of the schematic that each footprint stands for.
struct Pairs {
    parts: Vec<Vec<usize>>,
}

impl Pairs {
    /// By the path to the symbol, or by the reference for footprints without one.
    fn new(board: &Board, design: &Design) -> Pairs {
        let mut by_path = HashMap::new();
        let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
        for (i, p) in design.parts.iter().enumerate() {
            // Boards leave out the top page.
            let sheet = &design.sheets[p.sheet].path;
            let below = sheet[1..].find('/').map_or("", |at| &sheet[at + 1..]);
            by_path.insert(format!("{below}/{}", design.symbol(p).uuid), i);
            if !p.reference.ends_with('?') {
                by_name.entry(&p.reference).or_default().push(i);
            }
        }
        let parts = board.footprints.iter().map(|f| {
            let path = board.doc.find(f.node, "path").and_then(|n| board.doc.arg(n, 0));
            let path = path.map(|n| board.doc.raw(n).trim_matches('"'));
            let one = path.and_then(|p| by_path.get(p)).copied();
            // All units of a part have the same name.
            let name = one.map_or(f.reference(), |i| &design.parts[i].reference);
            let named = by_name.get(name).cloned();
            named.or(one.map(|i| vec![i])).unwrap_or_default()
        });
        Pairs { parts: parts.collect() }
    }

    fn footprints(&self, part: usize) -> impl Iterator<Item = u32> + '_ {
        (0..).zip(&self.parts).filter(move |(_, all)| all.contains(&part)).map(|(i, _)| i)
    }
}

/// What the selection of one is on the other, and how much of it is not there.
pub(crate) fn across(from: &Document, to: &Document) -> (Vec<Goal>, Vec<String>) {
    let mut goals = Vec::new();
    let mut missing = Vec::new();
    let pairs = match (&from.pages, &to.pages) {
        (None, Some(pages)) => Pairs::new(&from.board, &pages.design),
        (Some(pages), None) => Pairs::new(&to.board, &pages.design),
        _ => return (goals, missing),
    };
    for &t in &from.selection {
        let found = match (&from.pages, &to.pages) {
            (None, Some(pages)) => to_schematic(from, pages, &pairs, t),
            (Some(pages), None) => to_board(from, pages, to, &pairs, t),
            _ => Vec::new(),
        };
        let found = match found.is_empty() {
            false => found,
            // Wires, tracks and labels stand for their net.
            true if !matches!(t, Target::Part(_)) => {
                let net = to.net_named(from.net_name(from.net_of(t)));
                net.map(|n| Goal::Here(Target::Net(n))).into_iter().collect()
            }
            true => found,
        };
        if found.is_empty() {
            missing.push(from.brief(t));
        }
        for g in found {
            if !goals.contains(&g) {
                goals.push(g);
            }
        }
    }
    (goals, missing)
}

fn to_schematic(board: &Document, pages: &Pages, pairs: &Pairs, t: Target) -> Vec<Goal> {
    let design = &pages.design;
    let (footprint, pad) = match t {
        Target::Part(f) => (f, None),
        Target::Item(i) => match (board.item(i).source, board.part_of(i)) {
            (Source::Pad { footprint, pad }, _) => (footprint, Some(pad)),
            (_, Some(f)) => (f, None),
            _ => return Vec::new(),
        },
        Target::Net(_) => return Vec::new(),
    };
    let parts = pairs.parts[footprint as usize].iter().map(|&i| &design.parts[i]);
    let Some(pad) = pad else {
        return parts.map(|p| pages.part_goal(p)).collect();
    };
    let number = &board.board.footprints[footprint as usize].pads[pad as usize].number;
    let on_part = |p| {
        let pins = design.pins(p).filter(|pin| pin.pin.number == *number);
        let goal = |pin: PlacedPin| match pin.pin.hidden {
            true => pages.part_goal(p),
            false => pages.pin_goal(p, pin.index as u32),
        };
        pins.map(goal).collect::<Vec<_>>()
    };
    parts.flat_map(on_part).collect()
}

fn to_board(from: &Document, pages: &Pages, to: &Document, pairs: &Pairs, t: Target) -> Vec<Goal> {
    let board = &to.board;
    let page = pages.page();
    let first = pages.design.sheets[pages.sheet].parts.start;
    let (owner, pin) = match t {
        Target::Part(p) => (pages.owner(p), None),
        Target::Item(i) => match from.item(i).source {
            Source::Pin { symbol, pin } => (Owner::Symbol(symbol), Some(pin)),
            Source::Node(n) => match pages.what(n) {
                Some(What::Field(o, _)) => (o, None),
                _ => return Vec::new(),
            },
            _ => return Vec::new(),
        },
        Target::Net(_) => return Vec::new(),
    };
    let net = |name: &str| {
        let net = to.net_named(name).map(|n| Goal::Here(Target::Net(n)));
        net.into_iter().collect::<Vec<_>>()
    };
    let whole = |f: u32| Goal::Here(Target::Part(f));
    match owner {
        // All that is on the sheet and those below it.
        Owner::Sheet(_) => {
            let Some(sheet) = pages.below(owner) else { return Vec::new() };
            let above = format!("{}/", pages.design.sheets[sheet].path);
            let inside = |p: &usize| {
                let path = &pages.design.sheets[pages.design.parts[*p].sheet].path;
                format!("{path}/").starts_with(&above)
            };
            let all = (0..).zip(&pairs.parts).filter(|(_, parts)| parts.iter().any(inside));
            all.map(|(f, _)| whole(f)).collect()
        }
        Owner::Symbol(s) => {
            let symbol = &page.symbols[s as usize];
            if page.lib(symbol).is_some_and(|l| l.power != Power::No) {
                return net(from.net_name(from.net_of(t)));
            }
            let footprints = pairs.footprints(first + s as usize);
            let number = pin.and_then(|p| Some(&page.lib(symbol)?.pins[p as usize].number));
            let Some(number) = number else { return footprints.map(whole).collect() };
            let pads = footprints.flat_map(|f| {
                let pads = (0..).zip(&board.footprints[f as usize].pads);
                let same = pads.filter(|(_, p)| p.number == *number);
                same.map(move |(pad, _)| Source::Pad { footprint: f, pad })
            });
            let item = |s| to.scene.items.iter().position(|i| i.source == s);
            pads.filter_map(item).map(|i| Goal::Here(Target::Item(i as u32))).collect()
        }
        Owner::Label(_) | Owner::Directive(_) => net(from.net_name(from.net_of(t))),
    }
}
