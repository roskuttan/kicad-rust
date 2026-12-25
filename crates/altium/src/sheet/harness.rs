//! Harnesses: several nets, and buses, in one thick line. KiCad has buses with named members for
//! the same purpose.

use super::draw::middle;
use super::file::kind;
use super::lines::{is_near, touches};
use super::look::{self, from_top, pen, raw, size};
use super::page::{GRID, Maker, Port};
use crate::names;
use crate::props::Props;
use ecad_geom::{Pt, pt};
use ecad_import::schematic::{
    Direction, Figure, HAlign, Label, LabelKind, Paint, Shape, Text, TextStyle, VAlign, Way, Wire,
};
use ecad_import::{Level, Report};
use std::collections::{BTreeMap, HashSet};

/// The nets of each type of harness, by their names.
#[derive(Clone, Debug, Default)]
pub struct Harnesses(pub BTreeMap<String, Vec<String>>);

impl Harnesses {
    pub fn add(&mut self, kind: &str, member: &str) {
        let all = self.0.entry(word(kind)).or_default();
        let member = word(member);
        if !member.is_empty() && !all.contains(&member) {
            all.push(member);
        }
    }

    /// Reads a file with types, one in each line: `SPI=MISO,MOSI,SCK`.
    #[allow(dead_code, reason = "for project files, which come next")]
    pub fn read(&mut self, text: &str) {
        for line in text.lines() {
            if let Some((kind, members)) = line.trim().split_once('=') {
                members.split(',').for_each(|m| self.add(kind.trim(), m.trim()));
            }
        }
    }
}

/// A name that can be a part of a bus's name, which ends at spaces and braces.
fn word(s: &str) -> String {
    let name = names::net(s);
    name.replace("{slash}", "/").replace([' ', '{', '}', '"'], "_").replace('/', "{slash}")
}

/// KiCad's name for all nets of a harness.
pub fn bus_name(name: &str, kind: &str) -> String {
    format!("{}{{{}}}", word(name), word(kind))
}

struct Connector<'a> {
    props: &'a Props,
    /// Where the harness starts, and on which side that is.
    at: Pt,
    side: Way,
    corner: Pt,
    size: Pt,
    kind: String,
    /// Name, place, side, and the type of a harness in the harness.
    members: Vec<(String, Pt, Way, String)>,
}

impl Connector<'_> {
    fn touches(&self, p: Pt) -> bool {
        is_near(self.at, p)
    }
}

/// Finds out what is connected by harnesses and gives it names.
pub fn connect(
    maker: &mut Maker,
    harnesses: &[Wire],
    lines: &[Wire],
    ports: &[Port],
    labels: &[(&Props, Pt)],
    types: &mut Harnesses,
    report: &mut Report,
) {
    let connectors = connectors(maker);
    for c in &connectors {
        c.members.iter().for_each(|m| types.add(&c.kind, &m.0));
    }

    // Everything that a harness connects gets the number of its group.
    let mut group: Vec<usize> = (0..harnesses.len() + connectors.len()).collect();
    let mut merge = |a: usize, b: usize| {
        let (a, b) = (group[a], group[b]);
        group.iter_mut().filter(|g| **g == b).for_each(|g| *g = a);
    };
    for (i, a) in harnesses.iter().enumerate() {
        for (j, b) in harnesses.iter().enumerate().skip(i + 1) {
            if touches(a, b.from) || touches(a, b.to) || touches(b, a.from) || touches(b, a.to) {
                merge(i, j);
            }
        }
        for (j, c) in connectors.iter().enumerate() {
            if touches(a, c.at) {
                merge(i, harnesses.len() + j);
            }
        }
    }
    let is_harness = |p: &Props| !p.text("HARNESSTYPE").trim().is_empty();
    let mut taken: HashSet<String> = ports.iter().map(|p| word(p.props.text("NAME"))).collect();
    let mut numbers: Vec<usize> = group.clone();
    numbers.sort();
    numbers.dedup();
    let mut named: HashSet<Pt> = HashSet::new();
    for g in numbers {
        let lines_here: Vec<&Wire> =
            harnesses.iter().enumerate().filter(|(i, _)| group[*i] == g).map(|(_, w)| w).collect();
        let connectors_here: Vec<&Connector> = connectors
            .iter()
            .enumerate()
            .filter(|(i, _)| group[harnesses.len() + i] == g)
            .map(|(_, c)| c)
            .collect();
        let here = |p: Pt| {
            lines_here.iter().any(|w| touches(w, p)) || connectors_here.iter().any(|c| c.touches(p))
        };
        let label = labels.iter().find(|(_, at)| lines_here.iter().any(|w| touches(w, *at)));
        let port = ports.iter().find(|p| is_harness(p.props) && (here(p.start) || here(p.end)));
        let entry = maker.page.sheets.iter().find_map(|s| {
            let pin = s.pins.iter().find(|p| here(p.at))?;
            Some((s.name.value.clone(), pin.name.clone()))
        });
        let split = |name: &str| {
            let (name, kind) = name.split_once('{')?;
            Some((name.to_owned(), kind.trim_end_matches('}').to_owned()))
        };
        let entry = entry.and_then(|(sheet, name)| Some((sheet, split(&name)?)));
        let kind = connectors_here.first().map(|c| c.kind.clone());
        let kind = kind
            .or_else(|| port.map(|p| p.props.text("HARNESSTYPE").trim().to_owned()))
            .or_else(|| entry.as_ref().map(|(_, (_, kind))| kind.clone()));
        if kind.is_none_or(|k| k.is_empty()) {
            let text = "Signal harnesses without a type connect nothing";
            report.item(Level::Info, text, maker.job.name);
            continue;
        }

        // Its name: what is written on it, or that of its port. Entries of several sheets can
        // have the same name without being connected.
        let own = label.map(|(p, _)| word(p.text("TEXT")).replace("{slash}", "/"));
        let mut name = match (&own, port, &entry) {
            (Some(name), ..) => word(name),
            (None, Some(p), _) => word(p.props.text("NAME")),
            (None, None, Some((_, (name, _)))) => name.clone(),
            _ => "Harness".to_owned(),
        };
        if own.is_none() && port.is_none() && taken.contains(&name) {
            let first = match &entry {
                Some((sheet, _)) => format!("{}_{name}", word(sheet)),
                None => name.clone(),
            };
            name.clone_from(&first);
            for i in 1.. {
                if !taken.contains(&name) {
                    break;
                }
                name = format!("{first}{i}");
            }
        }
        taken.insert(name.clone());

        // The port says the name itself, and two entries need none.
        if own.is_some() || (port.is_none() && !connectors_here.is_empty()) {
            let (at, way, style) = match label {
                Some((p, at)) => (*at, look::way(p), maker.fonts.style(p.int("FONTID"))),
                None => {
                    let c = connectors_here.first();
                    let end = lines_here.first().map(|w| w.from);
                    let at = c.map(|c| c.at).or(end).unwrap_or_default();
                    (at, c.map_or(Way::Right, |c| c.side), TextStyle::default())
                }
            };
            let kind = LabelKind::Local;
            let direction = Direction::Passive;
            let name = bus_name(&name, types_name(&connectors_here, port, &entry));
            maker.page.labels.push(Label { kind, name, at, way, direction, style });
        }

        for c in &connectors_here {
            for (member, at, side, inner) in &c.members {
                if !inner.is_empty() {
                    let text = "Harnesses inside of harnesses are not connected. KiCad's buses cannot hold them";
                    report.item(Level::Lost, text, format!("{member} on {}", maker.job.name));
                    continue;
                }
                let used = lines.iter().any(|w| touches(w, *at))
                    || maker.is_hot(*at)
                    || ports.iter().any(|p| is_near(p.start, *at) || is_near(p.end, *at));
                if !used {
                    continue;
                }
                // It stands in the connector, as Altium writes the member there.
                let name = format!("{name}.{}", word(member));
                let room = if side.is_vertical() { c.size.y } else { c.size.x };
                let fits = room / name.chars().count().max(1) as i32 / 25_400 * 25_400;
                let height = fits.clamp(762_000, 1_270_000);
                maker.page.labels.push(Label {
                    kind: LabelKind::Local,
                    name,
                    at: maker.spots.find(*at).unwrap_or(*at),
                    way: side.back(),
                    direction: Direction::Passive,
                    style: TextStyle { size: pt(height, height), ..TextStyle::default() },
                });
                named.insert(*at);
            }
        }
    }
    connectors.iter().for_each(|c| draw(maker, c, &named));
}

fn types_name<'a>(
    connectors: &'a [&Connector],
    port: Option<&'a Port>,
    entry: &'a Option<(String, (String, String))>,
) -> &'a str {
    let kind = connectors.first().map(|c| c.kind.as_str());
    let kind = kind.or_else(|| port.map(|p| p.props.text("HARNESSTYPE").trim()));
    kind.or_else(|| entry.as_ref().map(|(_, (_, kind))| kind.as_str())).unwrap_or("")
}

fn connectors<'a>(maker: &Maker<'a>) -> Vec<Connector<'a>> {
    let file = maker.job.file;
    let mut out = Vec::new();
    for (i, r) in file.of_kind(kind::HARNESS_CONNECTOR) {
        let p = &r.props;
        let (x, y) = size(p, "LOCATION.X", "LOCATION.Y");
        let (w, h) = size(p, "XSIZE", "YSIZE");
        let on = |side: i64, along: f64| match side {
            1 => (Way::Right, maker.frame.pt((x + w, y - along))),
            2 => (Way::Up, maker.frame.pt((x + along, y))),
            3 => (Way::Down, maker.frame.pt((x + along, y - h))),
            _ => (Way::Left, maker.frame.pt((x, y - along))),
        };
        let side = p.int("HARNESSCONNECTORSIDE").unwrap_or(0);
        let (side, at) = on(side, raw(p, "PRIMARYCONNECTIONPOSITION"));
        let known = |p: Pt| maker.spots.find(p).unwrap_or(p);
        let mut c = Connector {
            props: p,
            at: known(at),
            side,
            corner: maker.frame.pt((x, y)),
            size: pt(look::nm(w), look::nm(h)),
            kind: String::new(),
            members: Vec::new(),
        };
        // Older files do not say which connector these belong to. They follow it.
        let next = |r: &&super::file::Record| r.kind != kind::HARNESS_CONNECTOR;
        for r in file.records[i + 1..].iter().take_while(next) {
            match r.kind {
                kind::HARNESS_TYPE => r.props.text("TEXT").trim().clone_into(&mut c.kind),
                kind::HARNESS_ENTRY => {
                    let e = &r.props;
                    let (side, at) = on(e.int("SIDE").unwrap_or(0), from_top(e));
                    let inner = e.text("HARNESSTYPE").trim().to_owned();
                    c.members.push((e.text("NAME").trim().to_owned(), known(at), side, inner));
                }
                _ => {}
            }
        }
        out.push(c);
    }
    out
}

/// The connector is only a drawing here. Members that connect to nothing have no label, so they
/// are written into it.
fn draw(maker: &mut Maker, c: &Connector, named: &HashSet<Pt>) {
    let color = look::color(c.props, "COLOR");
    let shape = Shape::Rect { a: c.corner, b: c.corner + c.size, radius: GRID / 4 };
    maker.page.figures.push(Figure { shape, pen: pen(c.props), paint: Paint::None });
    let style = TextStyle { color, ..TextStyle::default() };
    for (name, at, side, _) in c.members.iter().filter(|m| !named.contains(&m.1)) {
        let h_align = if *side == Way::Right { HAlign::Right } else { HAlign::Left };
        maker.page.texts.push(Text {
            text: names::plain(name),
            at: *at + side.back().point(GRID / 4),
            vertical: side.is_vertical(),
            style: TextStyle { h_align, v_align: VAlign::Center, ..style.clone() },
        });
    }
    let middle = middle(c.corner, c.corner + c.size);
    maker.page.texts.push(Text {
        text: names::plain(&c.kind),
        at: pt(middle.x, c.corner.y - GRID / 8),
        vertical: false,
        style: TextStyle { h_align: HAlign::Center, v_align: VAlign::Bottom, ..style },
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_buses() {
        assert_eq!(bus_name("GW0 SPI", "SPI"), "GW0_SPI{SPI}");

        let mut all = Harnesses::default();
        all.read("SPI=MISO,MOSI\r\nI2C=SCL,SDA");
        all.add("SPI", "CS 1");
        assert_eq!(all.0["SPI"], ["MISO", "MOSI", "CS_1"]);
    }
}
