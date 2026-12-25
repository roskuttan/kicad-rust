//! Puts a signal on a page. The net that a part leads to starts at the height of that part, and
//! everything on it is below, so the page is a tree that grows to the right.

use crate::find::{End, Pin, Series, Signal};
use ecad_geom::{MM, Nm, Pt, pt};
use ecad_roles::NetKind;
use ecad_schematic::{Design, Mirror, Nets, Page, Power, Turn};
use ecad_sexpr::{Doc, Style, escape, markup};
use std::collections::{BTreeSet, HashMap};
use std::fmt::Write;
use std::path::Path;

/// Half the usual distance of pins. Everything here is counted in these.
const STEP: Nm = 1_270_000;
/// The room around the drawing, with the frame.
const EDGE: i32 = 16;
/// The height of the title block.
const TITLE: i32 = 30;
/// Between the rows of small parts.
const ROW: i32 = 8;

const ROOT: &str = "10000000-0000-0000-0000-000000000000";

/// What a wire runs up and down on, where a net has several rows.
struct Trunk {
    x: i32,
    left: BTreeSet<i32>,
    right: BTreeSet<i32>,
}

struct Drawer<'a> {
    design: &'a Design,
    nets: &'a Nets,
    signal: &'a Signal,
    labels: &'a HashMap<usize, String>,
    libs: &'a mut Libs,
    text: &'a mut String,
    parts: &'a mut Vec<usize>,
    right: i32,
}

/// The library of the page.
struct Libs {
    doc: Doc,
    /// Those from the real design, by its page and place there.
    known: HashMap<(usize, usize), String>,
    count: usize,
}

pub fn draw(design: &Design, nets: &Nets, signals: &[Signal]) -> (Design, Vec<usize>) {
    let mut text = String::new();
    let mut parts = Vec::new();
    let doc = Doc::parse("(lib_symbols)").expect("a list");
    let mut libs = Libs { doc, known: HashMap::new(), count: 0 };
    let labels = labels(nets, signals);
    let (mut y, mut right) = (EDGE + 6, 0);
    for signal in signals {
        let mut d = Drawer {
            design,
            nets,
            signal,
            labels: &labels,
            libs: &mut libs,
            text: &mut text,
            parts: &mut parts,
            right: 0,
        };
        y = d.signal(y) + 6;
        right = right.max(d.right);
    }
    let size = [right + EDGE, y + TITLE].map(|v| f64::from(v) * 1.27);
    let paper = format!("\"User\" {:.2} {:.2}", size[0].max(180.0), size[1].max(100.0));
    let title = signals.iter().map(|s| title(nets, s)).collect::<Vec<_>>().join(", ");
    let page = format!(
        "(kicad_sch (version 20250114) (generator \"ecad\") (generator_version \"9.0\") (uuid \"{ROOT}\")\n\
         (paper {paper}) (title_block (title {}))\n{}\n{text}(sheet_instances (path \"/\" (page \"1\"))))",
        quote(&title),
        libs.doc.write(Style::Normal),
    );
    let page = Page::parse(page).expect("a page that was just written");
    (Design::new(Path::new("signal.kicad_sch"), page), parts)
}

/// The name without the sheets before it.
fn own_name(name: &str) -> String {
    markup::unescape(name.rsplit('/').next().unwrap_or(name))
}

/// The first name on the way that a person gave.
fn title(nets: &Nets, signal: &Signal) -> String {
    let names = || signal.nets.iter().map(|n| &nets.all[n.net].name);
    let given = names().find(|n| !is_made_up(n)).or(names().next());
    given.map_or(String::new(), |n| own_name(n))
}

/// Whether KiCad made this name from a pin.
fn is_made_up(name: &str) -> bool {
    name.starts_with("Net-(") || name.starts_with("unconnected-(")
}

/// What to write at each net: its own name, or the full one where two would be the same. Names
/// that KiCad made up are only shown where the net has to be found again.
fn labels(nets: &Nets, signals: &[Signal]) -> HashMap<usize, String> {
    let all: Vec<usize> = signals.iter().flat_map(|s| s.nets.iter().map(|n| n.net)).collect();
    let again: Vec<usize> = signals
        .iter()
        .flat_map(|s| {
            s.nets.iter().flat_map(|n| &n.branches).filter(|b| b.again).map(|b| s.nets[b.to].net)
        })
        .collect();
    let mut out = HashMap::new();
    for &n in &all {
        let name = &nets.all[n].name;
        let made_up = is_made_up(name);
        if made_up && !again.contains(&n) {
            continue;
        }
        let own = name.rsplit('/').next().unwrap_or(name);
        let alone = made_up
            || all.iter().filter(|m| nets.all[**m].name.rsplit('/').next() == Some(own)).count()
                == 1;
        out.insert(n, if alone && !made_up { own.to_owned() } else { name.clone() });
    }
    out
}

/// A long text without its end.
fn short(text: &str, room: i32) -> String {
    let room = room.max(16) as usize;
    if text.chars().count() <= room {
        text.to_owned()
    } else {
        text.chars().take(room - 1).chain(['…']).collect()
    }
}

/// About how wide a text is, in steps.
fn width(text: &str) -> i32 {
    (text.chars().count() as f64 * 0.95).ceil() as i32
}

impl Libs {
    fn add(&mut self, text: &str) {
        let node = self.doc.new_from_text(text).expect("a symbol that was just written");
        self.doc.append(self.doc.root(), node);
    }

    /// Takes a symbol over from the real design.
    fn of(&mut self, design: &Design, part: usize) -> Option<String> {
        let part = &design.parts[part];
        let (page, symbol) = (design.sheets[part.sheet].page, design.symbol(part));
        if let Some(name) = self.known.get(&(page, symbol.lib?)) {
            return Some(name.clone());
        }
        let from = design.page(part.sheet);
        let lib = from.lib(symbol)?;
        // Another page may have another symbol under this name.
        self.count += 1;
        let name = format!("S{}:{}", self.count, lib.name.rsplit(':').next()?);
        let node = self.doc.import(&from.doc, lib.node);
        let id = self.doc.arg(node, 0)?;
        self.doc.set_str(id, &name);
        self.doc.append(self.doc.root(), node);
        self.known.insert((page, symbol.lib?), name.clone());
        Some(name)
    }
}

impl Drawer<'_> {
    /// Gives the height below everything.
    fn signal(&mut self, y: i32) -> i32 {
        let label = self.room(0);
        let mut x = EDGE + 4;
        let mut bottom = y;
        let mut trunk = Trunk { x, left: BTreeSet::new(), right: BTreeSet::new() };
        if let Some(source) = self.signal.source.clone() {
            let w = self.box_width(&source);
            x += w + 2;
            // The value below the box can be wider than it.
            let value = &self.design.parts[source.pins[0].part].value;
            trunk.x = x + (3 + label).max(width(&short(value, w)) - w - 1);
            bottom = self.chip(&source, x, y, true);
            for k in 0..source.pins.len() as i32 {
                self.wire([x, y + 2 * k], [trunk.x, y + 2 * k]);
                trunk.left.insert(y + 2 * k);
            }
        } else {
            trunk.x = x + 1 + label;
            self.wire([x, y], [trunk.x, y]);
            trunk.left.insert(y);
        }
        self.label(0, x + 1, y);
        bottom.max(self.net(0, trunk, y))
    }

    /// How much room the name of a net takes.
    fn room(&self, net: usize) -> i32 {
        self.labels.get(&self.signal.nets[net].net).map_or(0, |l| width(&markup::unescape(l)) + 1)
    }

    fn label(&mut self, net: usize, x: i32, y: i32) {
        if let Some(name) = self.labels.get(&self.signal.nets[net].net) {
            let id = self.id();
            let (x, y) = (mm(x), mm(y));
            let name = quote(name);
            writeln!(
                self.text,
                "(label {name} (at {x} {y} 0) (effects (font (size 1.27 1.27)) (justify left bottom)) (uuid \"{id}\"))"
            )
            .expect("text");
        }
    }

    /// How many nets come after this one, at most.
    fn depth(&self, net: usize) -> usize {
        let after = self.signal.nets[net].branches.iter().filter(|b| !b.again);
        after.map(|b| 1 + self.depth(b.to)).max().unwrap_or(0)
    }

    /// Draws everything on a net, from the height `y` down, and gives the height below it.
    fn net(&mut self, net: usize, mut trunk: Trunk, y: i32) -> i32 {
        let data = self.signal.nets[net].clone();
        let mut at = y;
        // The longest way goes straight on.
        let mut branches = data.branches;
        branches.sort_by_key(|b| (b.again, std::cmp::Reverse(self.depth(b.to))));
        for b in branches {
            let length = b.through.iter().map(|s| self.length(s)).max().unwrap_or(6);
            let beside = b.through.iter().map(|s| self.beside(s)).max().unwrap_or(3);
            let x = trunk.x + beside + length;
            let mut next = Trunk {
                x: x + beside.max(3 + self.room(b.to)),
                left: BTreeSet::new(),
                right: BTreeSet::new(),
            };
            let mut below = at;
            for s in &b.through {
                trunk.right.insert(below);
                next.left.insert(below);
                let end = self.series(s, trunk.x + beside, below);
                self.wire([trunk.x, below], [trunk.x + beside, below]);
                self.wire([end, below], [next.x, below]);
                below += ROW;
            }
            self.label(b.to, x + 2, at);
            at = if b.again {
                self.right = self.right.max(next.x);
                self.trunk(&next);
                below
            } else {
                below.max(self.net(b.to, next, at))
            };
        }
        for g in &data.gaps {
            trunk.right.insert(at);
            let beside = self.beside(&g.part);
            self.wire([trunk.x, at], [trunk.x + beside, at]);
            let end = self.series(&g.part, trunk.x + beside, at);
            self.wire([end, at], [end + 2, at]);
            self.name_of(g.to, end + 2, at);
            at += ROW;
        }
        for e in &data.ends {
            for k in 0..e.pins.len() as i32 {
                trunk.right.insert(at + 2 * k);
                self.wire([trunk.x, at + 2 * k], [trunk.x + 4, at + 2 * k]);
            }
            at = self.chip(e, trunk.x + 4, at, false);
        }
        for s in &data.shunts {
            trunk.right.insert(at);
            let beside = self.beside(&s.part);
            self.wire([trunk.x, at], [trunk.x + beside, at]);
            let end = self.series(&s.part, trunk.x + beside, at);
            let far = end + beside + 1;
            self.wire([end, at], [far, at]);
            self.supply(s.to, far, at);
            at += ROW;
        }
        self.trunk(&trunk);
        at.max(y + ROW)
    }

    fn trunk(&mut self, t: &Trunk) {
        let all: Vec<i32> = t.left.union(&t.right).copied().collect();
        for w in all.windows(2) {
            self.wire([t.x, w[0]], [t.x, w[1]]);
        }
        for (i, y) in all.iter().enumerate() {
            let ways = [t.left.contains(y), t.right.contains(y), i > 0, i + 1 < all.len()];
            if ways.iter().filter(|w| **w).count() > 2 {
                let id = self.id();
                writeln!(
                    self.text,
                    "(junction (at {} {}) (diameter 0) (color 0 0 0 0) (uuid \"{id}\"))",
                    mm(t.x),
                    mm(*y)
                )
                .expect("text");
            }
        }
        self.right = self.right.max(t.x);
    }

    fn id(&self) -> String {
        format!("20000000-0000-0000-0000-{:012}", self.text.len())
    }

    fn wire(&mut self, a: [i32; 2], b: [i32; 2]) {
        if a != b {
            let id = self.id();
            let [a, b] = [a, b].map(|[x, y]| format!("(xy {} {})", mm(x), mm(y)));
            writeln!(
                self.text,
                "(wire (pts {a} {b}) (stroke (width 0) (type default)) (uuid \"{id}\"))"
            )
            .expect("text");
        }
    }

    /// How a part with two pins has to be turned so that a signal passes it from left to right,
    /// and the distance of the pins. `None` if it cannot be drawn with its own symbol.
    fn level(&self, s: &Series) -> Option<(Turn, i32, Nm, Pt)> {
        if s.near.part != s.far.part {
            return None;
        }
        let part = &self.design.parts[s.near.part];
        let lib = self.design.page(part.sheet).lib(self.design.symbol(part))?;
        let drawn = self.design.pins(part).count() == 2;
        let (a, b) = (lib.pins.get(s.near.pin)?.at, lib.pins.get(s.far.pin)?.at);
        let mut turns = [0, 90, 180, 270].into_iter().map(|t| (Turn::new(t, None::<Mirror>), t));
        let (turn, angle) = turns.find(|(t, _)| {
            let d = t.apply(b - a);
            d.y == 0 && d.x > 0
        })?;
        let length = turn.apply(b - a).x;
        let whole = drawn && length <= 16 * STEP;
        whole.then(|| (turn, angle, length, turn.apply(a)))
    }

    /// How many steps a part in the way takes.
    fn length(&self, s: &Series) -> i32 {
        self.level(s).map_or(6, |(_, _, length, _)| (length + STEP - 1) / STEP)
    }

    /// Draws a part from its near pin at a place, and gives where its far pin is.
    fn series(&mut self, s: &Series, x: i32, y: i32) -> i32 {
        let length = self.length(s);
        let part = &self.design.parts[s.near.part];
        let symbol = self.design.symbol(part);
        let (reference, value) = (part.reference.clone(), short(&part.value, 0));
        let level = self.level(s);
        let lib = level.and_then(|_| self.libs.of(self.design, s.near.part));
        let (lib, at, angle) = match (level, lib) {
            (Some((_, angle, _, near)), Some(lib)) => (lib, pt(x * STEP, y * STEP) - near, angle),
            _ => (self.plain(s), pt(x * STEP, y * STEP), 0),
        };
        let middle = x * STEP + length * STEP / 2;
        let fields = [("Reference", reference.as_str(), -5), ("Value", value.as_str(), 5)].map(
            |(name, text, off)| (name, text.to_owned(), pt(middle, y * STEP + off * STEP / 2), ""),
        );
        let (unit, body) =
            if angle == 0 && level.is_none() { (1, 1) } else { (part.unit, symbol.body) };
        self.symbol(&lib, at, angle, (unit, body), &fields, s.near.part);
        // Odd distances are made up by the wire.
        if let Some((_, _, exact, _)) = level.filter(|l| l.2 != length * STEP) {
            let [a, b] = [x * STEP + exact, (x + length) * STEP].map(ecad_geom::format_mm);
            let (id, y) = (self.id(), mm(y));
            writeln!(
                self.text,
                "(wire (pts (xy {a} {y}) (xy {b} {y})) (stroke (width 0) (type default)) (uuid \"{id}\"))"
            )
            .expect("text");
        }
        x + length
    }

    /// A box with two pins, for one of several resistors in a part and the like.
    fn plain(&mut self, s: &Series) -> String {
        self.libs.count += 1;
        let name = format!("S{}:Part", self.libs.count);
        let number = |p: Pin| quote(&self.number(p));
        let (a, b) = (number(s.near), number(s.far));
        let mut text = format!(
            "(symbol \"{name}\" (pin_names (offset 0) (hide yes)) (in_bom yes) (on_board yes)\n\
             (symbol \"Part_0_1\" (rectangle (start 2.54 1.016) (end 5.08 -1.016) (stroke (width 0.254) (type default)) (fill (type none))))\n\
             (symbol \"Part_1_1\""
        );
        for (x, angle, number) in [("0", 0, a), ("7.62", 180, b)] {
            write!(text, " {}", pin(x, "0", angle, "\"~\"", &number, "passive")).expect("text");
        }
        self.libs.add(&(text + "))"));
        name
    }

    fn number(&self, p: Pin) -> String {
        self.design
            .pin(&self.design.parts[p.part], p.pin)
            .map_or(String::new(), |p| p.pin.number.clone())
    }

    fn name(&self, p: Pin) -> String {
        let name = self.design.pin(&self.design.parts[p.part], p.pin).map_or("", |p| p.name);
        if name.is_empty() { "~".to_owned() } else { name.to_owned() }
    }

    fn box_width(&self, e: &End) -> i32 {
        let names = e.pins.iter().map(|p| width(&markup::unescape(&self.name(*p))) + 3);
        names.max().unwrap_or(0).max(8)
    }

    /// Draws a part as a box with only the pins that matter here, the first of them at a place.
    /// Gives the height below it.
    fn chip(&mut self, e: &End, x: i32, y: i32, to_the_right: bool) -> i32 {
        let (w, n) = (self.box_width(e), e.pins.len() as i32);
        self.libs.count += 1;
        let lib = format!("S{}:Box", self.libs.count);
        let side = if to_the_right { -1 } else { 1 };
        let (near, far) = (mm(2 * side), mm((2 + w) * side));
        let mut text = format!(
            "(symbol \"{lib}\" (pin_names (offset 1.016)) (in_bom yes) (on_board yes)\n\
             (symbol \"Box_0_1\" (rectangle (start {near} 2.54) (end {far} {}) (stroke (width 0.254) (type default)) (fill (type background))))\n\
             (symbol \"Box_1_1\"",
            mm(-2 * n)
        );
        for (k, p) in e.pins.iter().enumerate() {
            let kind = self.design.pin(&self.design.parts[p.part], p.pin).map(|q| {
                let doc = &self.design.page(self.design.parts[p.part].sheet).doc;
                // The kind is the first word of a pin.
                doc.arg(q.pin.node, 0).map_or("passive".to_owned(), |a| doc.text(a).into_owned())
            });
            let (name, number) = (self.name(*p), self.number(*p));
            let angle = if to_the_right { 180 } else { 0 };
            let kind = kind.unwrap_or("passive".to_owned());
            write!(
                text,
                " {}",
                pin("0", &mm(-2 * k as i32), angle, &quote(&name), &quote(&number), &kind)
            )
            .expect("text");
        }
        self.libs.add(&(text + "))"));
        let part = &self.design.parts[e.pins[0].part];
        let left = if to_the_right { x - 2 - w } else { x + 2 };
        let below = y + 2 * n;
        let mut sheets: Vec<String> = Vec::new();
        for p in &e.pins {
            let name = &self.design.sheets[self.design.parts[p.part].sheet].name;
            let name = markup::unescape(name.trim_matches('/'));
            if !name.is_empty() && !sheets.contains(&name) {
                sheets.push(name);
            }
        }
        let place = |dy: i32| pt(left * STEP, dy * STEP);
        let fields = [
            ("Reference", part.reference.clone(), place(y - 3), " (justify left)"),
            ("Value", short(&part.value, w), place(below + 1), " (justify left)"),
            ("Sheet", sheets.join(", "), place(below + 3), " (justify left)"),
        ];
        let widest = fields.iter().map(|f| width(&f.1)).max().unwrap_or(0).max(w);
        self.right = self.right.max(left + widest);
        self.symbol(&lib, pt(x * STEP, y * STEP), 0, (1, 1), &fields, e.pins[0].part);
        below + if fields[2].1.is_empty() { 7 } else { 9 }
    }

    /// The symbol of a supply, as on the real pages, or its name.
    fn supply(&mut self, net: usize, x: i32, y: i32) {
        let items = &self.nets.all[net].items;
        let found = items.iter().find_map(|(_, i)| match *i {
            ecad_schematic::Item::Pin { part, pin } => {
                let p = &self.design.parts[part as usize];
                let lib = self.design.page(p.sheet).lib(self.design.symbol(p))?;
                (lib.power != Power::No && p.value != "PWR_FLAG")
                    .then_some((part as usize, lib.pins.get(pin as usize)?))
            }
            _ => None,
        });
        if let Some((part, pin)) = found
            && let Some(lib) = self.libs.of(self.design, part)
        {
            let up = NetKind::of_name(&self.nets.all[net].name) != Some(NetKind::Ground);
            let p = &self.design.parts[part];
            let at = pt(x * STEP, y * STEP) - pin.at;
            let value = pt(x * STEP, y * STEP + if up { -3 } else { 3 } * STEP);
            let fields = [
                ("Reference", p.reference.clone(), at, " hide"),
                ("Value", p.value.clone(), value, ""),
            ];
            self.right = self.right.max(x + width(&p.value) / 2 + 1);
            self.symbol(&lib, at, 0, (1, 1), &fields, part);
            return;
        }
        self.name_of(net, x, y);
    }

    /// The wire on both sides of a part, so that its value does not run into anything.
    fn beside(&self, s: &Series) -> i32 {
        let value = short(&self.design.parts[s.near.part].value, 0);
        let wider =
            width(&value).max(width(&self.design.parts[s.near.part].reference)) - self.length(s);
        ((wider + 1) / 2 + 1).max(3)
    }

    /// Ends a wire with the name of the net behind it.
    fn name_of(&mut self, net: usize, x: i32, y: i32) {
        let name = own_name(&self.nets.all[net].name);
        self.right = self.right.max(x + width(&name) + 2);
        let (id, x, y, name) = (self.id(), mm(x), mm(y), quote(&name));
        writeln!(
            self.text,
            "(global_label {name} (shape passive) (at {x} {y} 0) (effects (font (size 1.27 1.27)) (justify left)) (uuid \"{id}\"))"
        )
        .expect("text");
    }

    fn symbol(
        &mut self,
        lib: &str,
        at: Pt,
        angle: i32,
        (unit, body): (u32, u32),
        fields: &[(&str, String, Pt, &str)],
        part: usize,
    ) {
        let id = self.id();
        let mm = ecad_geom::format_mm;
        let real = self.design.symbol(&self.design.parts[part]);
        let yes = |b: bool| if b { "yes" } else { "no" };
        let (bom, board, dnp) = (yes(real.in_bom), yes(real.on_board), yes(real.dnp));
        let mut text = format!(
            "(symbol (lib_id {}) (at {} {} {angle}) (unit {unit}) (body_style {body}) (in_bom {bom}) (on_board {board}) (dnp {dnp}) (uuid \"{id}\")",
            quote(lib),
            mm(at.x),
            mm(at.y)
        );
        // Texts turn with their symbol, so this keeps them level.
        let tilt = if angle % 180 == 0 { 0 } else { 90 };
        for (name, value, p, extra) in fields {
            let (hide, justify) =
                if *extra == " hide" { (" (hide yes)", "") } else { ("", *extra) };
            let value = quote(value);
            write!(
                text,
                "\n (property \"{name}\" {value} (at {} {} {tilt}){hide} (effects (font (size 1.27 1.27)){justify}))",
                mm(p.x), mm(p.y)
            )
            .expect("text");
        }
        let reference = quote(&fields[0].1);
        write!(
            text,
            "\n (instances (project \"\" (path \"/{ROOT}\" (reference {reference}) (unit {unit})))))\n"
        )
        .expect("text");
        self.text.push_str(&text);
        self.parts.push(part);
    }
}

fn pin(x: &str, y: &str, angle: i32, name: &str, number: &str, kind: &str) -> String {
    let font = "(effects (font (size 1.27 1.27)))";
    format!(
        "(pin {kind} line (at {x} {y} {angle}) (length 2.54) (name {name} {font}) (number {number} {font}))"
    )
}

fn mm(steps: i32) -> String {
    ecad_geom::format_mm(steps * STEP)
}

const _: () = assert!(STEP * 100 == 127 * MM);

fn quote(text: &str) -> String {
    format!("\"{}\"", escape(text))
}
