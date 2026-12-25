//! One sheet: its parts, wires and labels.

use super::check::Connected;
use super::look::{figures, placed, turn};
use super::scope::{Bus, PartInfo, Scope};
use super::symbol::{Gate, field_name, hidden};
use crate::package::variable;
use crate::values::{net, placeholder, text};
use crate::xml::Node;
use ecad_geom::{Nm, Pt, pt};
use ecad_import::apart::{Segment, keep_apart};
use ecad_import::lines::{cut, is_inside, touches};
use ecad_import::schematic::{
    Direction, Field, HAlign, Label, LabelKind, Page, Part, PartVariant, Pen, Sheet, Symbol, Text,
    Turn, Way, Wire,
};
use ecad_import::{Level, Report, labels};
use std::collections::{HashMap, HashSet};

/// A pin on the sheet.
struct Spot<'a> {
    at: Pt,
    way: Way,
    direction: &'a str,
    /// Its pads.
    numbers: Vec<String>,
    connected: bool,
    supply: bool,
}

/// The parts of a pin's name: the part, the gate and the pin.
pub type PinKey<'a> = (&'a str, &'a str, &'a str);

pub struct Maker<'a, 'b> {
    scope: &'b Scope<'a>,
    /// Which of its sheets it is.
    sheet: usize,
    pub page: Page,
    pins: HashMap<PinKey<'a>, Spot<'a>>,
    /// They have the names of nets that are in the file.
    segments: Vec<Segment>,
    pub connected: Connected,
    report: &'b mut Report,
}

fn place_of(sheet: usize, what: &str) -> String {
    format!("{what} on sheet {}", sheet + 1)
}

impl<'a, 'b> Maker<'a, 'b> {
    pub fn new(scope: &'b Scope<'a>, sheet: usize, report: &'b mut Report) -> Maker<'a, 'b> {
        Maker {
            scope,
            sheet,
            page: Page::default(),
            pins: HashMap::new(),
            segments: Vec::new(),
            connected: Connected::default(),
            report,
        }
    }

    /// Everything on a sheet. `symbols` are those of the parts.
    pub fn draw(&mut self, node: &'a Node, symbols: &[Symbol]) {
        for n in node.list("instances", "instance") {
            self.instance(n);
        }
        for n in node.list("nets", "net") {
            self.net(n);
        }
        let buses = self.buses(node);
        self.enter(&buses);
        self.keep_apart(symbols);
        self.page.wires = self.segments.iter().flat_map(|s| s.wires.clone()).collect();
        self.page.labels.extend(self.segments.iter().flat_map(|s| s.labels.clone()));
        self.dots(&buses);
        self.page.wires.extend(buses);
        self.hidden_gates(symbols);
        self.implied();
        for n in node.all("plain").flat_map(|p| &p.children) {
            self.plain(n);
        }
        self.name_nets(symbols);
        self.open_pins();
    }

    fn instance(&mut self, n: &'a Node) {
        let name = n.str("part");
        let Some(part) = self.scope.parts.get(name) else {
            let text = "Parts on a sheet that are not in the list of parts, or have no drawing in the file";
            self.report.item(Level::Lost, text, name);
            return;
        };
        let Some(gate) = part.gates.iter().find(|g| g.name == n.str("gate")) else {
            let text = "Gates that are not in the library of the file";
            self.report.item(Level::Lost, text, format!("{name} {}", n.str("gate")));
            return;
        };
        let turn = turn(n.rot());
        self.place(name, part, gate, n.at(), turn);
        let Some(placed) = self.page.parts.last_mut() else { return };
        if n.yes("smashed") == Some(true) {
            placed.fields.iter_mut().for_each(|f| f.hidden = true);
        }
        for a in n.all("attribute") {
            attribute(a, placed, &mut self.page.texts, &self.scope.hidden);
        }
    }

    /// Puts a gate on the page, with its values where the symbol has them.
    fn place(&mut self, name: &'a str, part: &PartInfo<'a>, gate: &Gate<'a>, at: Pt, turn: Turn) {
        let seen = |f: &Field| {
            let (vertical, style) = f.style.before(turn.back(), f.vertical);
            Field { at: at + turn.apply(f.at), vertical, style, ..f.clone() }
        };
        let field = |name: &str, value: &str| {
            let place = gate.places.iter().find(|f| f.name.eq_ignore_ascii_case(name));
            let place = place.map_or_else(|| Field { at, ..hidden(name, "") }, seen);
            Field { name: name.to_owned(), value: value.to_owned(), ..place }
        };
        let mut fields = vec![
            field("Reference", name),
            field("Value", &part.value),
            field("Footprint", &part.footprint),
            field("Datasheet", ""),
            field("Description", &part.description),
        ];
        for (name, value) in &part.attributes {
            match fields.iter_mut().find(|f| f.name.eq_ignore_ascii_case(name)) {
                Some(f) => f.value.clone_from(value),
                None => fields.push(field(name, value)),
            }
        }
        // A place for a value the part does not have shows it once it gets one.
        for f in &gate.places {
            if fields.iter().all(|o| !o.name.eq_ignore_ascii_case(&f.name)) {
                fields.push(seen(f));
            }
        }
        for p in &gate.pins {
            let spot = Spot {
                at: at + turn.apply(p.at),
                way: p.way.turned(turn),
                direction: p.direction,
                numbers: p.numbers.clone(),
                connected: false,
                supply: part.is_supply,
            };
            self.pins.insert((name, gate.name, p.name), spot);
        }
        self.page.parts.push(Part {
            key: format!("{name} {}", gate.name),
            symbol: part.symbol,
            unit: gate.unit,
            style: 1,
            at,
            turn,
            fields,
            not_in_bom: part.not_in_bom,
            not_on_board: part.not_on_board,
            not_in_positions: part.not_on_board,
            not_fitted: false,
            references: Vec::new(),
            variants: part.variants.clone(),
        });
    }

    fn net(&mut self, n: &'a Node) {
        let written = n.str("name");
        let Some(info) = self.scope.nets.get(written) else { return };
        let wanted = self.connected.nets.entry(info.name.clone()).or_default();
        wanted.class.clone_from(&info.class);
        for s in n.all("segment") {
            let mut pins = Vec::new();
            let mut supplied = false;
            for p in s.all("pinref") {
                if let Some(spot) = self.pins.get_mut(&(p.str("part"), p.str("gate"), p.str("pin")))
                {
                    spot.connected = true;
                    supplied |= spot.supply;
                    if !spot.supply {
                        let own = |n: &String| (p.str("part").to_owned(), n.clone());
                        wanted.pins.extend(spot.numbers.iter().map(own));
                    }
                    pins.push(spot.at);
                }
            }
            let mut wires = lines(s, false);
            for p in s.all("portref") {
                let name = net(p.str("port"));
                if let Some(line) = port_line(&self.page.sheets, p, &name, false) {
                    pins.push(line.from);
                    wires.push(line);
                    let key = p.str("moduleinst").to_owned();
                    self.connected.ports.push((vec![info.name.clone()], key, vec![name]));
                }
            }
            let mut hot = pins.clone();
            hot.extend(wires.iter().flat_map(|w| [w.from, w.to]));
            hot.extend(s.all("junction").map(Node::at));
            wires = cut(wires, &hot);
            let labels = s.all("label").filter_map(|l| {
                let at = nearest(&wires, &pins, l.at())?;
                let crossing = l.yes("xref") == Some(true) && self.scope.kind == LabelKind::Global;
                let kind = if crossing { LabelKind::Global } else { LabelKind::Local };
                Some(label(l, kind, info.name.clone(), at))
            });
            let labels: Vec<Label> = labels.collect();
            let net = written.to_owned();
            let named = supplied || !labels.is_empty();
            self.segments.push(Segment { net, wires, pins, labels, named, on_bus: false });
        }
    }

    /// Draws the buses with their labels. Gives their wires.
    fn buses(&mut self, node: &'a Node) -> Vec<Wire> {
        let mut out = Vec::new();
        for n in node.list("busses", "bus") {
            let name = self.scope.buses.get(n.str("name"));
            for s in n.all("segment") {
                let mut wires = lines(s, true);
                for p in s.all("portref") {
                    let raw = p.str("port");
                    let Some(inside) = Bus::read(raw) else { continue };
                    if let Some(line) = port_line(&self.page.sheets, p, &inside.name, true) {
                        wires.push(line);
                        let own = Bus::read(n.str("name")).map_or(Vec::new(), |b| b.members);
                        let key = p.str("moduleinst").to_owned();
                        self.connected.ports.push((own, key, inside.members));
                    }
                }
                let mut hot: Vec<Pt> = wires.iter().flat_map(|w| [w.from, w.to]).collect();
                hot.extend(s.all("junction").map(Node::at));
                let wires = cut(wires, &hot);
                let mut labels =
                    s.all("label").filter_map(|l| Some((l, nearest(&wires, &[], l.at())?)));
                let Some(name) = name else {
                    // KiCad would take its name for that of a net.
                    let named =
                        labels.map(|(l, at)| Text { at, ..written(l, text(n.str("name"))) });
                    self.page.texts.extend(named);
                    out.extend(wires);
                    continue;
                };
                let first = labels.next();
                let all = first.into_iter().chain(labels);
                let before = self.page.labels.len();
                for (l, at) in all {
                    self.page.labels.push(label(l, LabelKind::Local, name.clone(), at));
                }
                if before == self.page.labels.len()
                    && let Some(w) = wires.first()
                {
                    self.page.labels.push(plain_label(
                        name.clone(),
                        w.from,
                        Way::of(w.to - w.from),
                    ));
                }
                out.extend(wires);
            }
        }
        out
    }

    /// Wires that end on a bus get the short slanted line that KiCad has there.
    fn enter(&mut self, buses: &[Wire]) {
        const STEP: Nm = 2_540_000;
        for s in &mut self.segments {
            for w in &mut s.wires {
                for far in [false, true] {
                    let (end, other) = if far { (w.to, w.from) } else { (w.from, w.to) };
                    let Some(bus) = buses.iter().find(|b| touches(b, end)) else { continue };
                    s.on_bus = true;
                    let d = other - end;
                    let length = d.x.abs().max(d.y.abs());
                    if s.pins.contains(&end) || buses.iter().any(|b| touches(b, other)) {
                        continue;
                    }
                    let entry = |from, to| Wire { from, to, bus: false, pen: Pen::default() };
                    if d.x.abs() == d.y.abs() && length <= STEP {
                        // It is one already.
                        self.page.entries.push(entry(other, end));
                        (w.from, w.to) = (other, other);
                        break;
                    }
                    let along = Way::of(bus.to - bus.from);
                    if (d.x != 0 && d.y != 0) || Way::of(d).is_vertical() == along.is_vertical() {
                        continue;
                    }
                    let by = STEP.min(length / 2);
                    let start = end + Way::of(d).point(by);
                    let on = |way: Way| {
                        let to = end + way.point(by);
                        buses.iter().any(|b| touches(b, to)).then_some(to)
                    };
                    let down = if along.is_vertical() { Way::Down } else { Way::Right };
                    let Some(to) = on(down).or_else(|| on(down.back())) else { continue };
                    self.page.entries.push(entry(start, to));
                    if far { w.to = start } else { w.from = start }
                }
            }
            s.wires.retain(|w| w.from != w.to);
        }
    }

    /// What only touches on the sheet does not connect in Eagle, but would here.
    fn keep_apart(&mut self, symbols: &[Symbol]) {
        let open = self.pins.values().filter(|s| !s.connected).map(|s| s.at);
        let mut open: Vec<Pt> = open.collect();
        open.sort_by_key(|p| (p.x, p.y));
        let out = keep_apart(&mut self.segments, &open, &self.page.places(symbols));
        let shorter = "Wires that end where something else is without being connected to it now end a little earlier, because here they would connect";
        let around = "Wires that ran over something without being connected to it now lead around it, because here they would connect";
        let touching = "Wires that touch something without being connected to it in the original, but are here. Please move them apart";
        for (level, text, nets) in [
            (Level::Changed, shorter, out.shorter),
            (Level::Changed, around, out.around),
            (Level::Lost, touching, out.touching),
        ] {
            for name in nets {
                self.report.item(level, text, place_of(self.sheet, &net(&name)));
            }
        }
    }

    /// Dots where three or more things meet.
    fn dots(&mut self, buses: &[Wire]) {
        let mut count: HashMap<Pt, usize> = HashMap::new();
        for s in &self.segments {
            s.wires.iter().for_each(|w| {
                *count.entry(w.from).or_default() += 1;
                *count.entry(w.to).or_default() += 1;
            });
        }
        let spots = self.pins.values().map(|p| p.at);
        let boxes = self.page.sheets.iter().flat_map(|s| &s.pins).map(|p| p.at);
        for p in spots.chain(boxes) {
            count.entry(p).and_modify(|n| *n += 1);
        }
        let mut of_bus: HashMap<Pt, usize> = HashMap::new();
        buses.iter().flat_map(|w| [w.from, w.to]).for_each(|p| *of_bus.entry(p).or_default() += 1);
        let all = count.into_iter().chain(of_bus).filter(|(_, n)| *n >= 3).map(|(p, _)| p);
        let mut dots: Vec<Pt> = all.collect();
        dots.sort_by_key(|p| (p.x, p.y));
        dots.dedup();
        self.page.junctions.extend(dots);
    }

    /// Gates that are on no sheet but have supply pins. Eagle connects those by their names, here
    /// they have to be somewhere for that.
    fn hidden_gates(&mut self, symbols: &[Symbol]) {
        let Some(all) = self.scope.unplaced.get(&self.sheet) else { return };
        let space = self.page.bounds(symbols);
        let mut at = pt(snap(space.min.x), snap(space.max.y) + 12_700_000);
        for (name, gate) in all {
            let Some(part) = self.scope.parts.get(name) else { continue };
            let mut around = ecad_geom::Rect::EMPTY;
            for p in &gate.pins {
                around.add(p.at);
                around.add(p.at + p.way.point(7_620_000));
            }
            // Labels stand at its pins.
            let corner = pt(snap(around.min.x) - 12_700_000, snap(around.min.y) - 7_620_000);
            self.place(name, part, gate, at - corner, Turn::NONE);
            at.x += around.max.x - corner.x + 12_700_000;
            at.x = snap(at.x);
            let text = "Gates with supply pins that were on no sheet are now below the drawing, connected by the names of their pins";
            self.report.item(Level::Changed, text, format!("{name} {}", gate.name));
        }
    }

    /// Supply pins without a wire are on the net of their name.
    fn implied(&mut self) {
        let mut open: Vec<(&PinKey, &mut Spot)> =
            self.pins.iter_mut().filter(|(_, s)| !s.connected && s.direction == "pwr").collect();
        open.sort_by_key(|(k, _)| **k);
        let mut seen: HashSet<(Pt, String)> = HashSet::new();
        for ((part, _, pin), spot) in open {
            spot.connected = true;
            let name = self.scope.implied_net(pin);
            let wanted = self.connected.nets.entry(name.clone()).or_default();
            wanted.pins.extend(spot.numbers.iter().map(|n| ((*part).to_owned(), n.clone())));
            if seen.insert((spot.at, name.clone())) {
                let label = plain_label(name.clone(), spot.at, spot.way.back());
                let global = self.scope.kind == LabelKind::Global;
                let kind = if global { LabelKind::Global } else { LabelKind::Local };
                self.page.labels.push(Label { kind, ..label });
            }
            let text = "Supply pins without a wire, which Eagle connects by their names, now have a label that says so";
            self.report.item(Level::Info, text, format!("{part} {name}"));
        }
    }

    /// Everything without a meaning for the circuit.
    fn plain(&mut self, n: &Node) {
        if self.scope.hidden.contains(&n.layer()) {
            return;
        }
        match n.name.as_str() {
            "text" => {
                let content = match placeholder(&n.text) {
                    Some(name) => variable(&name),
                    None => text(&n.text),
                };
                if !content.trim().is_empty() {
                    self.page.texts.push(Text { at: n.at(), ..written(n, content) });
                }
            }
            "dimension" => {
                let text = "Dimensions on sheets";
                self.report.item(Level::Lost, text, format!("sheet {}", self.sheet + 1));
            }
            _ => self.page.figures.extend(figures(n, &mut self.page.texts)),
        }
    }

    /// Writes names of nets where KiCad needs to see them.
    fn name_nets(&mut self, symbols: &[Symbol]) {
        let all = self.scope.nets.values().filter(|n| n.shared).map(|n| n.name.clone());
        let mut shared: HashSet<String> = all.collect();
        let mut others: Vec<(String, Vec<Wire>)> = Vec::new();
        for s in &self.segments {
            let Some(info) = self.scope.nets.get(s.net.as_str()) else { continue };
            let wanted = info.shared || info.segments > 1 || info.has_own_name || s.on_bus;
            if s.named || !wanted {
                continue;
            }
            let at = s.wires.first().map(|w| (w.from, Way::of(w.to - w.from)));
            let pin = || {
                let spot = self.pins.values().find(|p| s.pins.contains(&p.at))?;
                Some((spot.at, spot.way.back()))
            };
            match (info.shared, at) {
                (false, Some(_)) => others.push((info.name.clone(), s.wires.clone())),
                (_, at) => {
                    if let Some((at, way)) = at.or_else(pin) {
                        self.page.labels.push(plain_label(info.name.clone(), at, way));
                    }
                }
            }
            if info.has_own_name {
                let text = "Names of nets that Eagle does not show now have a label, so that they stay the same";
                self.report.item(Level::Info, text, info.name.as_str());
            }
        }
        shared.extend(self.scope.shared_buses.iter().cloned());
        labels::raise(&mut self.page, symbols, &shared, self.scope.kind);
        labels::name_wires(&mut self.page, symbols, &others);
    }

    /// Eagle only asks for wires at inputs. All other pins may stay open, which is marked here.
    fn open_pins(&mut self) {
        let mut taken: HashMap<Pt, usize> = HashMap::new();
        self.pins.values().for_each(|s| *taken.entry(s.at).or_default() += 1);
        let mut marks: Vec<Pt> = Vec::new();
        for ((part, _, pin), s) in self.pins.iter().filter(|(_, s)| !s.connected && !s.supply) {
            let accepted = !matches!(s.direction, "in" | "pwr")
                || self.scope.approved.contains(&(*part, *pin));
            let touched =
                taken[&s.at] > 1 || self.page.wires.iter().any(|w| w.from == s.at || w.to == s.at);
            if accepted && s.direction != "nc" && !touched {
                marks.push(s.at);
            }
        }
        marks.sort_by_key(|p| (p.x, p.y));
        if !marks.is_empty() {
            let text = "Pins that are open in the original, too, have a mark that says so";
            self.report.item(
                Level::Info,
                text,
                format!("{} on sheet {}", marks.len(), self.sheet + 1),
            );
        }
        self.page.no_connects.extend(marks);
    }
}

/// The line that leads from the port of a module to where wires connect.
fn port_line(sheets: &[Sheet], port: &Node, name: &str, bus: bool) -> Option<Wire> {
    let own = sheets.iter().find(|b| b.key == port.str("moduleinst"))?;
    let pin = own.pins.iter().find(|p| p.name == name)?;
    let to = pin.at + pin.side.point(5_080_000);
    Some(Wire { from: pin.at, to, bus, pen: Pen::default() })
}

fn snap(v: Nm) -> Nm {
    v.div_euclid(2_540_000) * 2_540_000
}

fn lines(n: &Node, bus: bool) -> Vec<Wire> {
    let all = n.all("wire").map(|w| (w, w.place("x1", "y1"), w.place("x2", "y2")));
    // Wires look as they do everywhere here.
    let pen = |w| Pen { style: crate::draw::style(w), ..Pen::default() };
    all.filter(|(_, a, b)| a != b)
        .map(|(w, from, to)| Wire { from, to, bus, pen: pen(w) })
        .collect()
}

/// The place on wires that is the nearest to another one, or else a pin.
fn nearest(wires: &[Wire], pins: &[Pt], p: Pt) -> Option<Pt> {
    const STEP: Nm = 1_270_000;
    let on = |w: &Wire| {
        if touches(w, p) {
            return if is_inside(w, p) && w.from.x != w.to.x && w.from.y != w.to.y {
                w.from
            } else {
                p
            };
        }
        let between = |v: Nm, a: Nm, b: Nm| {
            let v = (v as f64 / STEP as f64).round() as Nm * STEP;
            v.clamp(a.min(b), a.max(b))
        };
        if w.from.x == w.to.x {
            pt(w.from.x, between(p.y, w.from.y, w.to.y))
        } else if w.from.y == w.to.y {
            pt(between(p.x, w.from.x, w.to.x), w.from.y)
        } else if p.distance(w.from) < p.distance(w.to) {
            w.from
        } else {
            w.to
        }
    };
    let all = wires.iter().map(on);
    let all: Vec<Pt> = if wires.is_empty() { pins.to_vec() } else { all.collect() };
    all.into_iter().min_by(|a, b| a.distance(p).total_cmp(&b.distance(p)))
}

fn plain_label(name: String, at: Pt, way: Way) -> Label {
    let style = Default::default();
    Label { kind: LabelKind::Local, name, at, way, direction: Direction::Passive, style }
}

fn label(n: &Node, kind: LabelKind, name: String, at: Pt) -> Label {
    let (vertical, style) = placed(n, Turn::NONE);
    let way = match (vertical, style.h_align) {
        (false, HAlign::Right) => Way::Left,
        (false, _) => Way::Right,
        (true, HAlign::Right) => Way::Down,
        (true, _) => Way::Up,
    };
    Label { kind, name, at, way, direction: Direction::Passive, style }
}

fn written(n: &Node, content: String) -> Text {
    let (vertical, style) = placed(n, Turn::NONE);
    Text { text: content, at: n.at(), vertical, style }
}

/// A value of a smashed part, which has a place of its own.
fn attribute(a: &Node, part: &mut Part, texts: &mut Vec<Text>, off: &HashSet<u32>) {
    let name = match a.str("name") {
        "" => return,
        name if name.eq_ignore_ascii_case("name") || name.eq_ignore_ascii_case("part") => {
            "Reference".to_owned()
        }
        name if name.eq_ignore_ascii_case("value") => "Value".to_owned(),
        name => field_name(name),
    };
    let display = a.get("display").unwrap_or("value");
    if a.get("x").is_none() || display == "off" || off.contains(&a.layer()) {
        return;
    }
    let text = written(a, String::new());
    if display == "name" {
        texts.push(Text { text: a.str("name").to_owned(), ..text });
        return;
    }
    let at = part.fields.iter().position(|f| f.name.eq_ignore_ascii_case(&name));
    let at = at.unwrap_or_else(|| {
        part.fields.push(hidden(&name, ""));
        part.fields.len() - 1
    });
    let f = &mut part.fields[at];
    (f.at, f.vertical, f.style) = (text.at, text.vertical, text.style);
    (f.hidden, f.show_name) = (false, display == "both");
}

/// The versions of a part that differ from the usual one.
pub fn variants(n: &Node, value_of: impl Fn(&str) -> Option<String>) -> Vec<PartVariant> {
    let one = |v: &Node| {
        let value = v.get("value").map(text).or_else(|| v.get("technology").and_then(&value_of));
        PartVariant {
            name: v.str("name").to_owned(),
            path: None,
            not_fitted: v.yes("populate") == Some(false),
            fields: value.map(|v| ("Value".to_owned(), v)).into_iter().collect(),
        }
    };
    n.all("variant").map(one).collect()
}
