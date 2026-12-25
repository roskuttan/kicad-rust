//! Schematics and whole libraries.

use super::blocks::{Block, kind};
use super::convert::{Names, attributes, drawn, numbered, packages, yes};
use super::rules;
use crate::sheet::pin_place;
use crate::xml::Node;
use ecad_geom::Pt;
use std::collections::{HashMap, HashSet};

fn list(name: &str, children: Vec<Node>) -> Node {
    Node { children, ..Node::new(name) }
}

fn described(text: &str) -> Node {
    Node { text: text.to_owned(), ..Node::new("description") }
}

/// A library of a file. Two of them can have the same name, so each has a number.
pub fn library(b: &Block, number: usize) -> Node {
    let parts: Vec<&Block> = b.all().collect();
    let of = |k: u8| parts.iter().find(|p| p.kind() == k);
    let name = parts.iter().map(|p| p.texts.last().map_or("", String::as_str));
    let name = name.clone().find(|n| !n.is_empty()).unwrap_or("library").to_owned();
    let packages = of(kind::PACKAGES).map_or_else(|| Node::new("packages"), |p| packages(p));
    let symbols = of(kind::SYMBOLS).map_or_else(|| Node::new("symbols"), |p| symbols(p));
    let mut names = Names::default();
    let sets = of(kind::DEVICES).into_iter().flat_map(|d| d.all());
    let sets = sets.filter(|d| d.kind() == kind::DEVICE);
    let sets = sets.map(|d| device_set(d, &symbols, &packages, &mut names)).collect();
    let mut n = Node::new("library").with("name", name).with("urn", number);
    n.children = vec![packages, symbols, list("devicesets", sets)];
    n
}

fn symbols(b: &Block) -> Node {
    let mut names = Names::default();
    let all = b.all().filter(|s| s.kind() == kind::SYMBOL);
    let one = |s: &Block| {
        let n = Node::new("symbol").with("name", names.unique(s.text(0), "SYMBOL"));
        Node { children: drawn(s.part(0)), ..n }
    };
    list("symbols", all.map(one).collect())
}

const LEVELS: [&str; 5] = ["must", "can", "next", "request", "always"];

fn device_set(b: &Block, symbols: &Node, packages: &Node, names: &mut Names) -> Node {
    let gates = b.part(1).iter().filter(|g| g.kind() == kind::GATE);
    let gate = |g: &Block| {
        Node::new("gate")
            .with("name", g.text(0))
            .with("symbol", numbered(&symbols.children, g.u16(14)).map_or("", |s| s.str("name")))
            .at_xy(g)
            .with("addlevel", LEVELS.get(g.byte(12) as usize).unwrap_or(&"next"))
    };
    let gates = list("gates", gates.map(gate).collect());
    let mut own = Names::default();
    let variants = b.part(0).iter().filter(|v| v.kind() == kind::VARIANT);
    let device = |v: &Block| {
        // The one without a name has two quotes instead.
        let name = v.text(1).trim_matches('\'');
        let name =
            if own.unique(name, "") == name { name.to_owned() } else { own.unique(name, "") };
        let package = numbered(&packages.children, v.u16(4));
        let mut n = Node::new("device").with("name", name);
        if let Some(p) = package {
            n = n.with("package", p.str("name"));
            n.children.push(connects(b, v, &gates, symbols, p));
        }
        n.children.push(technologies(v.text(0)));
        n
    };
    let devices = list("devices", variants.map(device).collect());
    let n = Node::new("deviceset").with("name", names.unique(b.text(2), "DEVICE"));
    let children = vec![described(b.text(1)), gates, devices];
    Node { children, ..n.with("prefix", b.text(0)) }
}

/// Their names stand one after the other. The highest bit marks the last letter of each, and stands
/// alone for the one without a name.
fn technologies(all: &str) -> Node {
    let mut out = Vec::new();
    let mut name = String::new();
    for c in all.chars().map(|c| c as u32 as u8) {
        name.extend(Some(c & 0x7f).filter(|c| *c != 0).map(char::from));
        if c & 0x80 != 0 {
            out.push(Node::new("technology").with("name", std::mem::take(&mut name)));
        }
    }
    if out.is_empty() {
        out.push(Node::new("technology").with("name", name));
    }
    list("technologies", out)
}

fn pins(symbol: Option<&Node>) -> impl Iterator<Item = &Node> {
    symbol.into_iter().flat_map(|s| s.all("pin"))
}

/// Which pads the pins have. Each pad has the numbers of its gate and its pin, in one or two bytes.
fn connects(set: &Block, device: &Block, gates: &Node, symbols: &Node, package: &Node) -> Node {
    let all = device.all().filter(|c| c.kind() == kind::CONNECTIONS);
    let bytes: Vec<u8> = all.flat_map(|c| c.bytes[2..].iter().copied()).collect();
    let (width, length) = (set.byte(7) & 15, if set.bit(7, 0x80) { 1 } else { 2 });
    let mut out: Vec<Node> = Vec::new();
    let pads = package.children.iter().filter(|c| matches!(c.name.as_str(), "pad" | "smd"));
    for (pad, entry) in pads.zip(bytes.chunks_exact(length)) {
        let entry = entry.iter().rev().fold(0, |v, b| v << 8 | u16::from(*b));
        let gate = numbered(&gates.children, entry >> width);
        let drawing = |g: &Node| symbols.all("symbol").find(|s| s.str("name") == g.str("symbol"));
        let symbol = gate.and_then(drawing);
        let number = usize::from(entry & ((1 << width) - 1));
        let pin = number.checked_sub(1).and_then(|i| pins(symbol).nth(i));
        let (Some(gate), Some(pin)) = (gate, pin) else { continue };
        let (gate, pin, pad) = (gate.str("name"), pin.str("name"), pad.str("name"));
        match out.iter_mut().find(|c| c.str("gate") == gate && c.str("pin") == pin) {
            Some(c) => {
                let both = format!("{} {pad}", c.str("pad"));
                *c = Node::new("connect").with("gate", gate).with("pin", pin).with("pad", both);
            }
            None => {
                out.push(Node::new("connect").with("gate", gate).with("pin", pin).with("pad", pad))
            }
        }
    }
    list("connects", out)
}

pub fn schematic(b: &Block, rest: &[u8]) -> Node {
    let libraries = b.part(0).iter().filter(|l| l.kind() == kind::LIBRARY).enumerate();
    let libraries = list("libraries", libraries.map(|(i, l)| library(l, i + 1)).collect());
    let globals = b.part(2).iter().filter(|a| a.kind() == kind::ATTRIBUTE);
    let global = |a: &Block| {
        let (name, value) = a.text(0).split_once('!').unwrap_or((a.text(0), ""));
        Node::new("attribute").with("name", name).with("value", value)
    };
    let globals = list("attributes", globals.map(global).collect());
    // A part with gates on several sheets is on each of them.
    let blocks = b.part(1).iter().filter(|s| s.kind() == kind::SHEET);
    let of_sheet: Vec<Vec<Node>> = blocks
        .clone()
        .map(|s| {
            let parts = s.part(1).iter().filter(|p| p.kind() == kind::PART);
            parts.map(|p| part(p, &libraries)).collect()
        })
        .collect();
    let all: Vec<Node> = of_sheet.iter().flatten().cloned().collect();
    let mut known = HashSet::new();
    let once = all.iter().filter(|p| known.insert(p.str("name")));
    let once: Vec<Node> = once.cloned().collect();
    let mut lists = [Vec::new(), once, all];
    let mut sheets = Vec::new();
    for (sheet, own) in blocks.zip(&of_sheet) {
        lists[0].clone_from(own);
        let lists = if of_sheet.len() > 1 { &lists[..] } else { &lists[..1] };
        sheets.push(self::sheet(sheet, own, lists, &libraries));
    }
    let [_, parts, _] = lists;
    let (parts, sheets) = (list("parts", parts), list("sheets", sheets));
    list("schematic", vec![libraries, globals, rules::classes(rest), parts, sheets])
}

fn part(b: &Block, libraries: &Node) -> Node {
    let library = numbered(&libraries.children, b.u16(4));
    let sets = library.and_then(|l| l.child("devicesets"));
    let set = sets.and_then(|s| numbered(&s.children, b.u16(6)));
    let devices = set.and_then(|s| s.child("devices"));
    let device = devices.and_then(|d| numbered(&d.children, u16::from(b.byte(8))));
    let technologies = device.and_then(|d| d.child("technologies"));
    let technology = technologies.and_then(|t| numbered(&t.children, b.u16(9)));
    let name = |n: Option<&Node>| n.map_or("", |n| n.str("name")).to_owned();
    let mut n = Node::new("part")
        .with("name", b.text(0))
        .with("library", name(library))
        .with("library_urn", b.u16(4))
        .with("deviceset", name(set))
        .with("device", name(device))
        .with("technology", name(technology));
    if !b.text(1).is_empty() {
        n = n.with("value", b.text(1));
    }
    n.children = attributes(b);
    n
}

/// The gates of the device of a part.
fn gates<'a>(part: &Node, libraries: &'a Node) -> Option<(&'a Node, &'a Node)> {
    let library = numbered(&libraries.children, part.str("library_urn").parse().ok()?)?;
    let mut sets = library.list("devicesets", "deviceset");
    Some((library, sets.find(|s| s.str("name") == part.str("deviceset"))?.child("gates")?))
}

fn instance(b: &Block, part: &Node, libraries: &Node) -> Node {
    let turn = b.u16(16);
    let gate = gates(part, libraries).and_then(|(_, g)| numbered(&g.children, b.u16(14)));
    let mirror = if turn & 0x1000 != 0 { "M" } else { "" };
    let n = Node::new("instance")
        .with("part", part.str("name"))
        .with("gate", gate.map_or("", |g| g.str("name")))
        .at_xy(b)
        .with("rot", format!("{mirror}R{}", (turn >> 10 & 3) * 90))
        .with("smashed", yes(b.bit(18, 1)));
    Node { children: attributes(b), ..n }
}

/// A sheet. `own` are its parts, and `lists` those that the numbers of parts can be about.
fn sheet(b: &Block, own: &[Node], lists: &[Vec<Node>], libraries: &Node) -> Node {
    let blocks = b.part(1).iter().filter(|p| p.kind() == kind::PART);
    let instances = blocks.zip(own).flat_map(|(b, part)| {
        let all = b.all().filter(|i| i.kind() == kind::INSTANCE);
        all.map(|i| instance(i, part, libraries))
    });
    let instances = list("instances", instances.collect());
    let segments = |b: &Block, pins: &Pins| -> Vec<Node> {
        let all = b.all().filter(|p| p.kind() == kind::PATH);
        all.map(|p| segment(p, pins)).collect()
    };
    let nets = |parts: &[Node]| {
        let pins = Pins { parts, libraries };
        let mut names = Names::default();
        let all = b.part(3).iter().filter(|n| n.kind() == kind::NET);
        let one = |n: &Block| {
            let node = Node::new("net").with("name", names.unique(n.text(0), "N$"));
            Node { children: segments(n, &pins), ..node.with("class", n.byte(13) & 15) }
        };
        list("nets", all.map(one).collect())
    };
    // Pins name their part by its number. Which list that counts in is not known for files with
    // several sheets, but the pins have to be where the wires are.
    let mut found: Option<(usize, Node)> = None;
    for parts in lists {
        let nets = nets(parts);
        let hits = hits(&nets, &instances, libraries, own);
        if found.as_ref().is_none_or(|f| hits > f.0) {
            found = Some((hits, nets));
        }
    }
    let nets = found.map_or_else(|| Node::new("nets"), |(_, n)| n);
    let none = Pins { parts: &[], libraries };
    let buses = b.part(2).iter().filter(|n| n.kind() == kind::BUS);
    let bus = |n: &Block| Node {
        children: segments(n, &none),
        ..Node::new("bus").with("name", n.text(0))
    };
    let buses = list("busses", buses.map(bus).collect());
    let plain = list("plain", drawn(b.part(0)));
    list("sheet", vec![plain, instances, buses, nets])
}

/// What the numbers of pins mean.
struct Pins<'a> {
    parts: &'a [Node],
    libraries: &'a Node,
}

fn segment(b: &Block, pins: &Pins) -> Node {
    let pinref = |r: &Block| {
        let part = numbered(pins.parts, r.u16(4))?;
        let (library, gates) = gates(part, pins.libraries)?;
        let gate = numbered(&gates.children, r.u16(6))?;
        let pin = self::pins(symbol(library, gate)).nth(usize::from(r.u16(8)).checked_sub(1)?)?;
        let n = Node::new("pinref").with("part", part.str("name")).with("gate", gate.str("name"));
        Some(n.with("pin", pin.str("name")))
    };
    let refs = b.all().filter(|r| r.kind() == kind::PIN_REF).filter_map(pinref);
    let mut children: Vec<Node> = refs.collect();
    children.extend(drawn(b.part(0)));
    list("segment", children)
}

fn symbol<'a>(library: &'a Node, gate: &Node) -> Option<&'a Node> {
    library.list("symbols", "symbol").find(|s| s.str("name") == gate.str("symbol"))
}

/// How many pins of nets are where their wires are.
fn hits(nets: &Node, instances: &Node, libraries: &Node, parts: &[Node]) -> usize {
    let mut places: HashMap<(&str, &str), (&Node, Option<&Node>)> = HashMap::new();
    for i in &instances.children {
        let symbol = parts.iter().find(|p| p.str("name") == i.str("part")).and_then(|part| {
            let (library, gates) = gates(part, libraries)?;
            symbol(library, gates.all("gate").find(|g| g.str("name") == i.str("gate"))?)
        });
        places.insert((i.str("part"), i.str("gate")), (i, symbol));
    }
    let place = |r: &Node| {
        let (instance, symbol) = places.get(&(r.str("part"), r.str("gate")))?;
        let pin = pins(*symbol).find(|p| p.str("name") == r.str("pin"))?;
        Some(pin_place(instance, pin))
    };
    let segments = nets.children.iter().flat_map(|n| &n.children);
    let of_one = segments.map(|s| {
        let wires: Vec<[Pt; 2]> =
            s.all("wire").map(|w| [w.place("x1", "y1"), w.place("x2", "y2")]).collect();
        let ends = |p: &Pt| wires.iter().flatten().any(|q| q == p);
        s.all("pinref").filter_map(place).filter(ends).count()
    });
    of_one.sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_technologies() {
        let names = |all: &[u8]| -> Vec<String> {
            let all: String = all.iter().map(|b| *b as char).collect();
            technologies(&all).children.iter().map(|t| t.str("name").to_owned()).collect()
        };
        assert_eq!(names(b""), [""]);
        assert_eq!(names(b"\x80-1\xb6-2\xb5-4\xb0"), ["", "-16", "-25", "-40"]);
        assert_eq!(names(b"H\xc3L\xd3"), ["HC", "LS"]);
    }
}
