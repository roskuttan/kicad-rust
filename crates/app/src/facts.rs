//! What the side panel says about something on the board.

use crate::document::{Document, Goal, Target, track_length};
use crate::keep;
use ecad_board::{BarcodeKind, Layer, LayerSet, NetId, PadKind, PadShape, Text, ViaKind};
use ecad_geom::Nm;
use ecad_scene::Source;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Unit {
    #[default]
    Millimetre,
    Mil,
    Inch,
}

impl Unit {
    pub const ALL: [Unit; 3] = [Unit::Millimetre, Unit::Mil, Unit::Inch];

    pub fn next(self) -> Unit {
        match self {
            Unit::Millimetre => Unit::Mil,
            Unit::Mil => Unit::Inch,
            Unit::Inch => Unit::Millimetre,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Unit::Millimetre => "mm",
            Unit::Mil => "mil",
            Unit::Inch => "in",
        }
    }

    /// Nanometres in one.
    pub fn size(self) -> f64 {
        match self {
            Unit::Millimetre => 1e6,
            Unit::Mil => 25_400.0,
            Unit::Inch => 25_400_000.0,
        }
    }

    /// A coordinate, always with the same number of digits.
    pub fn place(self, nm: f64) -> String {
        let digits = match self {
            Unit::Millimetre => 3,
            Unit::Mil => 1,
            Unit::Inch => 4,
        };
        format!("{:.digits$}", nm / self.size())
    }

    /// A length, without zeros at the end.
    pub fn length(self, nm: f64) -> String {
        let digits = match self {
            Unit::Millimetre => 4,
            Unit::Mil => 2,
            Unit::Inch => 5,
        };
        let s = format!("{:.digits$}", nm / self.size());
        let s = s.trim_end_matches('0').trim_end_matches('.');
        format!("{} {}", if s == "-0" { "0" } else { s }, self.name())
    }

    pub(crate) fn size_of(self, x: Nm, y: Nm) -> String {
        if x == y {
            return self.length(x as f64);
        }
        let x = self.length(x as f64);
        let x = x.trim_end_matches(self.name()).trim_end();
        format!("{x} × {}", self.length(y as f64))
    }
}

/// Something else to look at.
#[derive(Clone, PartialEq, Debug)]
pub struct Link {
    pub label: String,
    pub note: String,
    pub target: Goal,
}

#[derive(Clone, PartialEq, Default, Debug)]
pub struct Facts {
    pub kind: String,
    pub title: String,
    pub rows: Vec<(&'static str, String)>,
    /// More rows, under names that people chose.
    pub fields: Vec<(String, String)>,
    pub links_title: String,
    pub links: Vec<Link>,
}

impl Document {
    /// The user's name for a layer.
    pub fn layer_name(&self, l: Layer) -> String {
        let user = self.board.layers.iter().find(|d| d.layer == l);
        user.and_then(|d| d.user_name.clone()).unwrap_or_else(|| l.name())
    }

    fn layer_names(&self, set: LayerSet) -> String {
        let names: Vec<String> = set.iter().map(|l| self.layer_name(l)).collect();
        names.join(", ")
    }

    /// A few words for the status bar.
    pub fn brief(&self, t: Target) -> String {
        let f = self.facts(t, Unit::Millimetre);
        let net = connected(self.net_name(self.net_of(t)));
        match t {
            Target::Item(_) if !net.is_empty() && net != f.title => {
                format!("{}  {}  {net}", f.kind, f.title)
            }
            _ => format!("{}  {}", f.kind, f.title),
        }
        .trim()
        .to_owned()
    }

    pub fn facts(&self, t: Target, unit: Unit) -> Facts {
        if let Some(pages) = &self.pages {
            return self.page_facts(pages, t, unit);
        }
        match t {
            Target::Part(f) => self.part_facts(f, unit),
            Target::Net(n) => self.net_facts(n, unit),
            Target::Item(i) => {
                let item = *self.item(i);
                let mut facts = self.item_facts(item.source, unit);
                if item.net != NetId::NONE {
                    facts.links_title = "Net".to_owned();
                    facts.links.insert(0, self.net_link(item.net));
                }
                facts
            }
        }
    }

    /// A text as it is drawn, on one line.
    fn words(&self, t: &Text) -> String {
        let text = ecad_scene::shown(&t.text, &self.board, None, &t.layer.name());
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    pub(crate) fn net_link(&self, n: NetId) -> Link {
        let target = Goal::Here(Target::Net(n));
        Link { label: self.net_name(n).to_owned(), note: String::new(), target }
    }

    fn part_facts(&self, f: u32, unit: Unit) -> Facts {
        let fp = &self.board.footprints[f as usize];
        let side = if fp.side == Layer::B_CU { "back" } else { "front" };
        let at = fp.transform.translate;
        let mut rows = vec![
            ("Value", fp.value().to_owned()),
            ("Footprint", fp.lib_id.clone()),
            ("X", unit.length(at.x as f64)),
            ("Y", unit.length(at.y as f64)),
            ("Rotation", degrees(fp.transform.rotate.0)),
            ("Place", keep::words(keep::field_of(fp), unit)),
            ("Fitted", if fp.has_attribute("dnp") { "no" } else { "yes" }.to_owned()),
        ];
        if fp.locked {
            rows.push(("Locked", "yes".to_owned()));
        }
        rows.retain(|r| !r.1.is_empty());
        let links = fp
            .pads
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.number.is_empty())
            .filter_map(|(i, p)| {
                Some(Link {
                    label: p.number.clone(),
                    note: self.net_name(p.net).to_owned(),
                    target: Goal::Here(Target::Item(self.pad_item(f, i as u32)?)),
                })
            })
            .collect();
        Facts {
            kind: format!("Part on the {side}"),
            title: fp.reference().to_owned(),
            rows,
            links_title: "Pads".to_owned(),
            links,
            ..Facts::default()
        }
    }

    fn net_facts(&self, n: NetId, unit: Unit) -> Facts {
        let mut links = Vec::new();
        let (mut tracks, mut vias, mut zones) = (0, 0, 0);
        for &i in self.net_items(n) {
            match self.item(i).source {
                Source::Pad { footprint, pad } => {
                    let fp = &self.board.footprints[footprint as usize];
                    links.push(Link {
                        label: format!("{}  {}", fp.reference(), fp.pads[pad as usize].number),
                        note: fp.value().to_owned(),
                        target: Goal::Here(Target::Item(i)),
                    });
                }
                Source::Track(_) => tracks += 1,
                Source::Via(_) => vias += 1,
                Source::Zone(_) | Source::FootprintZone { .. } => zones += 1,
                _ => {}
            }
        }
        let mut rows = vec![("Pads", links.len().to_string())];
        let open = self.loose.as_ref().map_or(0, |l| l.count_of(n));
        rows.extend((open > 0).then(|| ("Still to connect", open.to_string())));
        if tracks > 0 {
            rows.push(("Track length", unit.length(self.net_length(n).round())));
            rows.push(("Tracks", tracks.to_string()));
        }
        rows.extend((vias > 0).then(|| ("Vias", vias.to_string())));
        rows.extend((zones > 0).then(|| ("Zones", zones.to_string())));
        Facts {
            kind: "Net".to_owned(),
            title: self.net_name(n).to_owned(),
            rows,
            links_title: "Pads".to_owned(),
            links,
            ..Facts::default()
        }
    }

    fn item_facts(&self, source: Source, unit: Unit) -> Facts {
        let board = &self.board;
        let part = |f: u32| {
            let fp = &board.footprints[f as usize];
            (
                fp,
                vec![Link {
                    label: fp.reference().to_owned(),
                    note: fp.value().to_owned(),
                    target: Goal::Here(Target::Part(f)),
                }],
            )
        };
        let text_rows = |t: &Text| {
            vec![("Layer", self.layer_name(t.layer)), ("Size", unit.size_of(t.size.x, t.size.y))]
        };
        match source {
            Source::Track(i) => {
                let t = &board.tracks[i as usize];
                Facts {
                    kind: if t.mid.is_some() { "Track arc" } else { "Track" }.to_owned(),
                    title: self.layer_name(t.layer),
                    rows: vec![
                        ("Width", unit.length(t.width as f64)),
                        ("Length", unit.length(track_length(t).round())),
                    ],
                    ..Facts::default()
                }
            }
            Source::Via(i) => {
                let v = &board.vias[i as usize];
                let kind = match v.kind {
                    ViaKind::Through => "Via",
                    ViaKind::Blind => "Blind via",
                    ViaKind::Buried => "Buried via",
                    ViaKind::Micro => "Micro via",
                };
                let span = format!("{} to {}", self.layer_name(v.top), self.layer_name(v.bottom));
                Facts {
                    kind: kind.to_owned(),
                    title: span,
                    rows: vec![
                        ("Diameter", unit.length(v.size_on(v.top) as f64)),
                        ("Hole", unit.length(v.drill as f64)),
                        ("X", unit.length(v.position.x as f64)),
                        ("Y", unit.length(v.position.y as f64)),
                    ],
                    ..Facts::default()
                }
            }
            Source::Pad { footprint, pad } => {
                let (fp, links) = part(footprint);
                let p = &fp.pads[pad as usize];
                let side = if fp.side == Layer::B_CU { Layer::B_CU } else { Layer::F_CU };
                let copper = p.stack.on(side);
                let shape = match copper.shape {
                    PadShape::Circle => "circle",
                    PadShape::Oval => "oval",
                    PadShape::Rect => "rectangle",
                    PadShape::RoundRect { .. } => "rounded rectangle",
                    PadShape::ChamferedRect { .. } => "rectangle with cut corners",
                    PadShape::Trapezoid { .. } => "trapezoid",
                    PadShape::Custom { .. } => "custom",
                };
                let size = unit.size_of(copper.size.x, copper.size.y);
                let mut rows = vec![("Size", size), ("Shape", shape.to_owned())];
                if let Some(d) = p.drill {
                    let size = if d.slot {
                        unit.size_of(d.size.x, d.size.y)
                    } else {
                        unit.length(d.size.x as f64)
                    };
                    rows.push(("Hole", size));
                }
                Facts {
                    kind: match p.kind {
                        PadKind::Mechanical => "Hole",
                        _ => "Pad",
                    }
                    .to_owned(),
                    title: format!("{} {}", fp.reference(), p.number).trim().to_owned(),
                    rows,
                    links_title: "Part".to_owned(),
                    links,
                    ..Facts::default()
                }
            }
            Source::Zone(i) => {
                let z = &board.zones[i as usize];
                let net = match z.net {
                    NetId::NONE => crate::settings::NO_NET.to_owned(),
                    net => self.net_name(net).to_owned(),
                };
                Facts {
                    kind: "Zone".to_owned(),
                    title: if z.name.is_empty() {
                        self.layer_names(z.layers)
                    } else {
                        z.name.clone()
                    },
                    rows: vec![
                        ("Net", net),
                        ("Layers", self.layer_names(z.layers)),
                        ("Priority", z.priority.to_string()),
                        ("Clearance", unit.length(z.clearance as f64)),
                        ("Thinnest part", unit.length(z.min_thickness as f64)),
                    ],
                    ..Facts::default()
                }
            }
            Source::Shape(i) => {
                let s = &board.shapes[i as usize];
                Facts {
                    kind: "Drawing".to_owned(),
                    title: self.layer_names(s.layers),
                    rows: vec![("Line width", unit.length(s.width as f64))],
                    ..Facts::default()
                }
            }
            Source::Text(i) => {
                let t = &board.texts[i as usize];
                Facts {
                    kind: "Text".to_owned(),
                    title: self.words(t),
                    rows: text_rows(t),
                    ..Facts::default()
                }
            }
            Source::TextBox(i) => {
                let t = &board.text_boxes[i as usize].text;
                Facts {
                    kind: "Text box".to_owned(),
                    title: self.words(t),
                    rows: text_rows(t),
                    ..Facts::default()
                }
            }
            Source::Table(i) => {
                let t = &board.tables[i as usize];
                let rows = t.cells.len() / t.columns.max(1);
                Facts {
                    kind: "Table".to_owned(),
                    title: format!("{} × {rows}", t.columns),
                    rows: vec![("Layer", self.layer_name(t.layer))],
                    ..Facts::default()
                }
            }
            Source::Node(_) | Source::Pin { .. } | Source::Frame(_) => Facts::default(),
            Source::Target(i) => {
                let t = &board.targets[i as usize];
                Facts {
                    kind: "Alignment target".to_owned(),
                    title: self.layer_name(t.layer),
                    rows: vec![("Size", unit.length(t.size as f64))],
                    ..Facts::default()
                }
            }
            Source::Barcode(i) => {
                let b = &board.barcodes[i as usize];
                let kind = match b.kind {
                    BarcodeKind::Code39 => "Code 39",
                    BarcodeKind::Code128 => "Code 128",
                    BarcodeKind::Qr(_) => "QR",
                    BarcodeKind::MicroQr(_) => "Micro QR",
                    BarcodeKind::DataMatrix => "Data Matrix",
                };
                let size =
                    format!("{} × {}", unit.length(b.size.x as f64), unit.length(b.size.y as f64));
                Facts {
                    kind: "Barcode".to_owned(),
                    title: self.words(&b.text),
                    rows: vec![
                        ("Kind", kind.to_owned()),
                        ("Size", size),
                        ("Layer", self.layer_name(b.layer)),
                    ],
                    ..Facts::default()
                }
            }
            Source::Dimension(i) => {
                let d = &board.dimensions[i as usize];
                Facts {
                    kind: "Dimension".to_owned(),
                    title: unit.length(d.start.distance(d.end).round()),
                    rows: vec![("Layer", self.layer_name(d.text.layer))],
                    ..Facts::default()
                }
            }
            Source::FootprintShape { footprint, .. }
            | Source::FootprintText { footprint, .. }
            | Source::FootprintZone { footprint, .. }
            | Source::FootprintTextBox { footprint, .. }
            | Source::FootprintTable { footprint, .. }
            | Source::FootprintDimension { footprint, .. }
            | Source::FootprintBarcode { footprint, .. } => {
                let (fp, links) = part(footprint);
                Facts {
                    kind: "Part of".to_owned(),
                    title: fp.reference().to_owned(),
                    links_title: "Part".to_owned(),
                    links,
                    ..Facts::default()
                }
            }
        }
    }
}

/// KiCad gives pins without a wire a net of their own with a long name.
pub(crate) fn connected(net: &str) -> &str {
    if net.starts_with("unconnected-(") { "not connected" } else { net }
}

pub(crate) fn degrees(a: f64) -> String {
    let s = format!("{:.2}", a.rem_euclid(360.0));
    format!("{}°", s.trim_end_matches('0').trim_end_matches('.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_are_short_and_exact() {
        assert_eq!(Unit::Millimetre.length(250_000.0), "0.25 mm");
        assert_eq!(Unit::Millimetre.length(12_000_000.0), "12 mm");
        assert_eq!(Unit::Mil.length(254_000.0), "10 mil");
        assert_eq!(Unit::Inch.length(2_540_000.0), "0.1 in");
        assert_eq!(Unit::Millimetre.length(-1.0), "0 mm");
        assert_eq!(Unit::Millimetre.size_of(1_000_000, 500_000), "1 × 0.5 mm");
        assert_eq!(degrees(-90.0), "270°");
    }
}
