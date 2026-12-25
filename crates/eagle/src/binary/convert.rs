//! Blocks as the elements they are in newer files.

use super::blocks::{Block, kind};
use super::rules;
use crate::xml::Node;
use std::collections::HashMap;
use std::f64::consts::TAU;

/// Lengths are in tenths of a micrometre.
fn mm(v: impl Into<f64>) -> f64 {
    v.into() / 1e4
}

fn yes(v: bool) -> &'static str {
    if v { "yes" } else { "no" }
}

/// A turn of twelve bits, with its flags.
fn rot(b: &Block, at: usize, mirror: bool, spin: bool) -> String {
    let degrees = (b.u16(at) & 0xfff) as f64 * 360.0 / 4096.0;
    let flag = |yes: bool, c: &'static str| if yes { c } else { "" };
    format!("{}{}R{degrees}", flag(spin, "S"), flag(mirror, "M"))
}

impl Node {
    fn at_xy(self, b: &Block) -> Node {
        self.with("x", mm(b.i32(4))).with("y", mm(b.i32(8)))
    }

    fn corners(self, b: &Block) -> Node {
        self.with("x1", mm(b.i32(4)))
            .with("y1", mm(b.i32(8)))
            .with("x2", mm(b.i32(12)))
            .with("y2", mm(b.i32(16)))
    }
}

/// The curve of an arc of which the ends and the middle are known.
fn curve(a: (f64, f64), b: (f64, f64), center: (f64, f64), left: bool) -> f64 {
    let angle = |p: (f64, f64)| (p.1 - center.1).atan2(p.0 - center.0);
    let turn = (angle(b) - angle(a)).rem_euclid(TAU);
    (if left { turn } else { turn - TAU }).to_degrees()
}

/// A line or an arc. `arc` is 0 for a line.
fn wire(b: &Block, arc: u8) -> Node {
    let mut n = Node::new("wire").with("layer", b.byte(3)).with("width", mm(2 * b.u16(20) as i32));
    match b.byte(22) & 3 {
        1 => n = n.with("style", "longdash"),
        2 => n = n.with("style", "shortdash"),
        3 => n = n.with("style", "dashdot"),
        _ => {}
    }
    if b.bit(22, 0x10) {
        n = n.with("cap", "flat");
    }
    let left = b.bit(22, 0x20);
    let sign = if left { 1.0 } else { -1.0 };
    match arc {
        0 => n.corners(b),
        // A part of a circle between two axes, or half of one.
        0x78..=0x7b => n.corners(b).with("curve", 90.0 * sign),
        0x7c..=0x7f => n.corners(b).with("curve", 180.0 * sign),
        // The middle is written between the ends, with the signs in one byte.
        _ => {
            let long = |at: usize, sign: u8| {
                let v = b.low(at, 3) as f64;
                if b.bit(19, sign) { v - 16_777_216.0 } else { v }
            };
            let (p, q) = ((long(4, 2), long(8, 4)), (long(12, 8), long(16, 16)));
            let c = b.low(7, 1) | b.low(11, 1) << 8 | b.low(15, 1) << 16;
            let c = if b.bit(19, 1) { c as f64 - 16_777_216.0 } else { c as f64 };
            let (dx, dy) = (q.0 - p.0, q.1 - p.1);
            let middle = ((p.0 + q.0) / 2.0, (p.1 + q.1) / 2.0);
            let n =
                n.with("x1", mm(p.0)).with("y1", mm(p.1)).with("x2", mm(q.0)).with("y2", mm(q.1));
            if dx == 0.0 && dy == 0.0 {
                return n;
            }
            let center = if dx.abs() < dy.abs() {
                (c, middle.1 - (c - middle.0) * dx / dy)
            } else {
                (middle.0 - (c - middle.1) * dy / dx, c)
            };
            n.with("curve", curve(p, q, center, left))
        }
    }
}

/// A text or something else that is written somewhere.
fn text(name: &str, b: &Block) -> Node {
    let flags = b.byte(17);
    Node::new(name)
        .at_xy(b)
        .with("layer", b.byte(3))
        .with("size", mm(2 * b.u16(12) as i32))
        .with("ratio", b.u16(14) >> 2 & 0x1f)
        .with("rot", rot(b, 16, flags & 0x10 != 0, flags & 0x40 != 0))
}

/// Most of what is drawn, which is the same everywhere.
fn drawn(all: &[Block]) -> Vec<Node> {
    let mut out: Vec<Node> = Vec::new();
    for b in all {
        let node = match b.kind() {
            kind::WIRE => wire(b, b.byte(23)),
            kind::ARC => wire(b, if b.byte(23) == 0 { 0x81 } else { b.byte(23) + 0x77 }),
            kind::CIRCLE => Node::new("circle")
                .at_xy(b)
                .with("layer", b.byte(3))
                .with("radius", mm(b.i32(12)))
                .with("width", mm(2 * b.u16(20) as i32)),
            kind::RECTANGLE => Node::new("rectangle")
                .corners(b)
                .with("layer", b.byte(3))
                .with("rot", rot(b, 20, false, false)),
            kind::POLYGON => polygon(b),
            kind::HOLE => Node::new("hole").at_xy(b).with("drill", mm(2 * b.u16(12) as i32)),
            kind::FRAME => frame(b),
            kind::TEXT => Node { text: b.text(0).to_owned(), ..text("text", b) },
            kind::LONG_TEXT => {
                // It belongs to the one before.
                if let Some(last) = out.last_mut().filter(|n| n.name == "text") {
                    b.text(0).clone_into(&mut last.text);
                }
                continue;
            }
            kind::PAD => pad(b),
            kind::SMD => smd(b),
            kind::PIN => pin(b),
            kind::VIA => via(b),
            kind::JUNCTION => Node::new("junction").at_xy(b),
            _ => continue,
        };
        out.push(node);
    }
    out
}

fn polygon(b: &Block) -> Node {
    let flags = b.byte(19);
    let mut n = Node::new("polygon")
        .with("layer", b.byte(18))
        .with("width", mm(2 * b.u16(12) as i32))
        .with("spacing", mm(2 * b.u16(14) as i32))
        .with("isolate", mm(2 * b.u16(16) as i32))
        .with("pour", if flags & 1 != 0 { "hatch" } else { "solid" })
        .with("rank", flags >> 1 & 7)
        .with("orphans", yes(flags & 0x40 != 0))
        .with("thermals", yes(flags & 0x80 != 0));
    // Its border is written as lines.
    for line in drawn(&b.all().cloned().collect::<Vec<_>>()).iter().filter(|n| n.name == "wire") {
        let mut corner = Node::new("vertex").with("x", line.str("x1")).with("y", line.str("y1"));
        if let Some(curve) = line.get("curve") {
            corner = corner.with("curve", curve);
        }
        n.children.push(corner);
    }
    n
}

fn frame(b: &Block) -> Node {
    let borders = b.byte(22);
    Node::new("frame")
        .corners(b)
        .with("layer", b.byte(3))
        .with("columns", b.byte(20))
        .with("rows", b.byte(21))
        .with("border-bottom", yes(borders & 1 != 0))
        .with("border-right", yes(borders & 2 != 0))
        .with("border-top", yes(borders & 4 != 0))
        .with("border-left", yes(borders & 8 != 0))
}

const PAD_SHAPES: [&str; 5] = ["square", "round", "octagon", "long", "offset"];

fn pad(b: &Block) -> Node {
    let n = Node::new("pad")
        .at_xy(b)
        .with("name", b.text(0))
        .with("drill", mm(2 * b.u16(12) as i32))
        .with("diameter", mm(2 * b.u16(14) as i32))
        .with("shape", PAD_SHAPES.get(b.byte(2) as usize).unwrap_or(&"round"));
    flags(n, b)
}

fn smd(b: &Block) -> Node {
    let n = Node::new("smd")
        .at_xy(b)
        .with("name", b.text(0))
        .with("layer", b.byte(3))
        .with("dx", mm(2 * b.u16(12) as i32))
        .with("dy", mm(2 * b.u16(14) as i32))
        .with("roundness", b.byte(2));
    flags(n, b)
}

/// The bits say what is not there.
fn flags(n: Node, b: &Block) -> Node {
    n.with("rot", rot(b, 16, false, false))
        .with("stop", yes(!b.bit(18, 1)))
        .with("cream", yes(!b.bit(18, 2)))
        .with("thermals", yes(!b.bit(18, 4)))
        .with("first", yes(b.bit(18, 8)))
}

fn via(b: &Block) -> Node {
    let (a, z) = (b.byte(16) & 15, b.byte(16) >> 4);
    Node::new("via")
        .at_xy(b)
        .with("extent", format!("{}-{}", a.min(z) + 1, a.max(z) + 1))
        .with("drill", mm(2 * b.u16(12) as i32))
        .with("diameter", mm(2 * b.u16(14) as i32))
        .with("shape", PAD_SHAPES.get(b.byte(2) as usize).unwrap_or(&"round"))
        .with("alwaysstop", yes(b.bit(17, 1)))
}

fn pin(b: &Block) -> Node {
    let one = |all: &[&'static str], i: u8| all.get(i as usize).copied().unwrap_or("");
    let kinds = ["nc", "in", "out", "io", "oc", "pwr", "pas", "hiz", "sup"];
    Node::new("pin")
        .at_xy(b)
        .with("name", b.text(0))
        .with("visible", one(&["off", "pad", "pin", "both"], b.byte(2) >> 6))
        .with("length", one(&["point", "short", "middle", "long"], b.byte(12) >> 4 & 3))
        .with("direction", one(&kinds, b.byte(12) & 15))
        .with("function", one(&["none", "dot", "clk", "dotclk"], b.byte(2) & 3))
        .with("rot", format!("R{}", (b.byte(12) >> 6) as u32 * 90))
}

pub fn drawing(b: &Block, rest: &[u8]) -> Node {
    let mut out = Node::new("drawing");
    let mut layers = Node::new("layers");
    for c in b.all() {
        match c.kind() {
            kind::LAYER => layers
                .children
                .push(Node::new("layer").with("number", c.byte(3)).with("name", c.text(0))),
            kind::BOARD => out.children.push(board(c, rest)),
            kind::LIBRARY => out.children.push(library(c, 0)),
            _ => {}
        }
    }
    out.children.insert(0, layers);
    out
}

/// Names that are missing or that are there already get a number.
#[derive(Default)]
struct Names(HashMap<String, usize>);

impl Names {
    fn unique(&mut self, name: &str, instead: &str) -> String {
        let name = if name.is_empty() { instead } else { name };
        let count = self.0.entry(name.to_owned()).or_default();
        *count += 1;
        if *count > 1 { format!("{name}_{count}") } else { name.to_owned() }
    }
}

fn packages(b: &Block) -> Node {
    let mut out = Node::new("packages");
    let mut names = Names::default();
    for p in b.all().filter(|p| p.kind() == kind::PACKAGE) {
        let name = names.unique(p.text(1), "PACKAGE");
        let mut n = Node::new("package").with("name", name);
        let mut description = Node::new("description");
        p.text(0).clone_into(&mut description.text);
        n.children.push(description);
        n.children.extend(drawn(p.part(0)));
        out.children.push(n);
    }
    out
}

/// A library of a file. Two of them can have the same name, so each has a number.
fn library(b: &Block, number: usize) -> Node {
    let parts: Vec<&Block> = b.all().collect();
    let name = parts.iter().map(|p| p.texts.last().map_or("", String::as_str));
    let name = name.clone().find(|n| !n.is_empty()).unwrap_or("library").to_owned();
    let mut n = Node::new("library").with("name", name).with("urn", number);
    n.children.extend(parts.iter().filter(|p| p.kind() == kind::PACKAGES).map(|p| packages(p)));
    n
}

fn board(b: &Block, rest: &[u8]) -> Node {
    let mut out = Node::new("board");
    let mut libraries = Node::new("libraries");
    for (i, l) in b.part(0).iter().enumerate() {
        let mut n = Node::new("library").with("name", l.texts.last().map_or("", String::as_str));
        n.children.push(packages(l));
        libraries.children.push(n.with("urn", i + 1));
    }
    let mut elements = Node::new("elements");
    for e in b.part(2) {
        elements.children.push(element(e, &libraries));
    }
    let mut signals = Node::new("signals");
    let mut names = Names::default();
    for s in b.part(3).iter().filter(|s| s.kind() == kind::SIGNAL) {
        let name = names.unique(s.text(0), "N$");
        let mut n = Node::new("signal").with("name", name).with("class", s.byte(13) & 15);
        for c in s.part(0) {
            if c.kind() == kind::CONTACT_REF {
                n.children.extend(contact(c, &elements, &libraries));
            }
        }
        n.children.extend(drawn(s.part(0)));
        signals.children.push(n);
    }
    let mut plain = Node::new("plain");
    plain.children = drawn(b.part(1));
    out.children = vec![plain, libraries, rules::classes(rest)];
    out.children.extend(rules::design_rules(rest));
    out.children.extend([elements, signals]);
    out
}

/// The one with a number, which counts from 1.
fn numbered(all: &[Node], number: u16) -> Option<&Node> {
    all.get((number as usize).checked_sub(1)?)
}

fn element(b: &Block, libraries: &Node) -> Node {
    let library = numbered(&libraries.children, b.u16(12));
    let package = library.and_then(|l| numbered(&l.child("packages")?.children, b.u16(14)));
    let names = b.all().find(|c| c.kind() == kind::ELEMENT_NAMES);
    let name = names.map_or("", |n| n.text(0));
    let smashed = b.all().any(|c| c.kind() != kind::ELEMENT_NAMES);
    let mut n = Node::new("element")
        .at_xy(b)
        .with("name", name)
        .with("value", names.map_or("", |n| n.text(1)))
        .with("library", library.map_or("", |l| l.str("name")))
        .with("library_urn", b.u16(12))
        .with("package", package.map_or("", |p| p.str("name")))
        .with("rot", rot(b, 16, b.bit(17, 0x10), b.bit(17, 0x40)))
        .with("smashed", yes(smashed));
    let mut long = None;
    for c in b.all().collect::<Vec<_>>().iter().rev() {
        let written = long.take().unwrap_or(c.text(0));
        let (name, value) = match c.kind() {
            kind::NAME => ("NAME", None),
            kind::VALUE => ("VALUE", None),
            // Its name and its value are one text.
            kind::ATTRIBUTE => match written.split_once('!') {
                Some((name, value)) => (name, Some(value)),
                None => (written, None),
            },
            kind::LONG_TEXT => {
                long = Some(c.text(0));
                continue;
            }
            _ => continue,
        };
        let shown = ["off", "value", "name", "both"][(c.byte(2) & 3) as usize];
        let mut a = text("attribute", c).with("name", name).with("display", shown);
        if let Some(value) = value {
            a = a.with("value", value);
        }
        n.children.insert(0, a);
    }
    n
}

/// The pad a signal reaches, which is written as numbers.
fn contact(b: &Block, elements: &Node, libraries: &Node) -> Option<Node> {
    let element = numbered(&elements.children, b.u16(4))?;
    let library = numbered(&libraries.children, element.str("library_urn").parse().ok()?)?;
    let name = element.str("package");
    let package = library.list("packages", "package").find(|p| p.str("name") == name)?;
    let mut pads = package.children.iter().filter(|c| matches!(c.name.as_str(), "pad" | "smd"));
    let pad = pads.nth((b.u16(6) as usize).checked_sub(1)?)?;
    let n = Node::new("contactref").with("element", element.str("name"));
    Some(n.with("pad", pad.str("name")))
}
