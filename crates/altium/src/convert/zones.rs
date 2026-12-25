use super::edge::vertices;
use super::{Converter, Owner};
use crate::names;
use crate::props::Props;
use crate::records::Forbids;
use crate::rules::{Joint, Rule};
use crate::scope::{Scope, Subject, What};
use crate::shapes;
use ecad_geom::{Angle, Chain, Nm};
use ecad_import::board::*;
use ecad_import::{Level, outline};
use ecad_poly::{Corners as Growing, PolySet};

/// KiCad does not allow thinner copper in areas.
const THINNEST: Nm = 25_000;

/// A part of an area that forbids something.
pub struct KeepoutShape {
    pub owner: Owner,
    pub layers: LayerSet,
    pub forbids: Forbids,
    pub area: PolySet,
}

/// How zones take in pads where no rule says it.
const USUAL: Joint =
    Joint { connect: Connect::Thermal, gap: 254_000, spoke: 254_000, turned: false };

impl Converter<'_> {
    pub fn usual_joint(&self, hole: bool) -> Joint {
        self.rules.usual("PolygonConnect").map_or(USUAL, |r| r.joint(hole))
    }

    /// The strongest rule of a kind that is about this polygon and everything else.
    fn polygon_rule<'a>(&'a self, kind: &'a str, s: &Subject) -> Option<&'a Rule> {
        let holds = |q: &crate::scope::Scope| q.is_all() || q.holds(s, &self.classes) == Some(true);
        self.rules.of_kind(kind).find(|r| {
            let [a, b] = &r.scopes;
            a.is_all() && holds(b) || b.is_all() && holds(a)
        })
    }

    pub fn read_polygons(&mut self) {
        let doc = self.doc;
        for p in &doc.polygons {
            let zone = self.polygon(p);
            self.polygons.push(zone.is_some().then_some(self.board.zones.len()));
            if let Some(z) = zone {
                self.board.zones.push(z);
                self.poured.push(PolySet::new());
                self.pour_order.push(p.int("POURINDEX").unwrap_or(i64::MAX));
            }
        }
    }

    fn polygon(&mut self, p: &Props) -> Option<Zone> {
        let name = names::numbered_letters(p.text("NAME").trim());
        let mut chain = shapes::outline(&vertices(p))?;
        let Some(layer) = self.layers.named(p.text("LAYER")).filter(|l| l.is_copper()) else {
            self.report.item(Level::Lost, "Copper areas on layers the board does not have", name);
            return None;
        };
        if p.yes("SHELVED") {
            let text = "Shelved copper areas, which are not part of the board, were left out";
            self.report.item(Level::Info, text, name);
            return None;
        }
        let plane = p.text("POLYGONTYPE") == "Split Plane";
        let net = self.net(p.int("NET").and_then(|n| usize::try_from(n).ok()));
        let length = |k: &str| p.length(k).unwrap_or(0);
        let line = length("TRACKWIDTH");

        let mut hatch = None;
        let mut min_thickness = length("NECKWIDTHTHRESHOLD");
        let style = p.text("HATCHSTYLE");
        if !plane && !matches!(style, "" | "Solid") {
            // The middle of its outermost lines runs along the outline.
            let mut area = shapes::area(&chain, &[]);
            area.inflate(line / 2, Growing::ChamferAcute, outline::ERROR);
            if let Some(p) = area.polygons.first() {
                chain = Chain::from_points(p.outline.clone());
            }
            let (w, h) = area.bounds().size();
            let gap = if style == "None" { w.max(h) as Nm } else { length("GRIDSIZE") - line };
            hatch = Some(Hatch {
                line_width: line.max(THINNEST),
                gap: gap.max(THINNEST),
                angle: Angle(if style == "45Degree" { 45.0 } else { 0.0 }),
                smoothing: 0,
                smoothing_ratio: 0.1,
                min_hole_ratio: 0.3,
            });
            min_thickness = line;
            if matches!(style, "Horizontal" | "Vertical") {
                let text = "Copper areas hatched in one direction are hatched in both when they are poured again";
                self.report.item(Level::Changed, text, name.as_str());
            }
        }

        let subject = Subject {
            what: What::Polygon,
            net: &self.net_names[net],
            name: &name,
            top: layer == Layer::F_CU,
            bottom: layer == Layer::B_CU,
            inner: !layer.is_outer_copper(),
            ..Subject::default()
        };
        let clearance = if plane {
            self.rules
                .about("PlaneClearance", &subject, &self.classes)
                .and_then(|r| r.props.length("CLEARANCE"))
        } else {
            self.polygon_rule("Clearance", &subject).and_then(Rule::polygon_gap)
        };
        let kind = if plane { "PlaneConnect" } else { "PolygonConnect" };
        let joints = [true, false]
            .map(|hole| self.polygon_rule(kind, &subject).map_or(USUAL, |r| r.joint(hole)));

        let mut z = Zone::new(vec![chain], LayerSet::of(&[layer]));
        z.net = net;
        z.locked = p.yes("LOCKED");
        z.clearance = clearance.unwrap_or(254_000);
        z.min_thickness = min_thickness.max(THINNEST);
        z.connect = zone_connect(joints);
        let thermal = if joints[0].connect == Connect::Thermal { joints[0] } else { joints[1] };
        (z.thermal_gap, z.spoke_width) = (thermal.gap, thermal.spoke.max(z.min_thickness));
        z.islands = if plane || p.yes("REMOVEDEAD") {
            Islands::Remove
        } else if p.yes("REMOVEISLANDSBYAREA") {
            // In square units of a ten thousandth of a mil.
            Islands::RemoveBelow(p.number("AREATHRESHOLD").unwrap_or(0.0) * 2.54 * 2.54)
        } else {
            Islands::Keep
        };
        z.hatch = hatch;
        z.name = name;
        self.planes_poured |= plane;
        Some(z)
    }

    /// Planes that are not split have no polygon. They fill the whole board.
    pub fn read_planes(&mut self, edge: Option<&Chain>) {
        let planes: Vec<(u32, Layer)> = self.layers.planes().collect();
        for (number, layer) in planes {
            if self
                .board
                .zones
                .iter()
                .any(|z| z.keepout.is_none() && !z.teardrop && z.layers.contains(layer))
            {
                continue;
            }
            let index = number - crate::records::layer::PLANE_1 + 1;
            let name = self.doc.board.text(&format!("PLANE{index}NETNAME")).to_owned();
            let Some(net) = self.net_names.iter().position(|n| *n == name && !n.is_empty()) else {
                continue;
            };
            let Some(edge) = edge else { continue };
            let subject =
                Subject { what: What::Polygon, net: &name, inner: true, ..Subject::default() };
            let gap = self.rules.about("PlaneClearance", &subject, &self.classes);
            let gap = gap.and_then(|r| r.props.length("CLEARANCE"));
            let joint =
                self.polygon_rule("PlaneConnect", &subject).map_or(USUAL, |r| r.joint(true));
            let mut z = Zone::new(vec![edge.clone()], LayerSet::of(&[layer]));
            (z.net, z.name) = (net, self.layers.name(number));
            (z.connect, z.thermal_gap, z.spoke_width) =
                (joint.connect, joint.gap, joint.spoke.max(z.min_thickness));
            z.clearance = gap.unwrap_or(254_000);
            self.board.zones.push(z);
            self.planes_poured = true;
        }
    }

    /// Rooms hold the parts of a class together, and design rules can speak of what is in them.
    pub fn read_rooms(&mut self) {
        let mut rooms = Vec::new();
        for r in self.rules.of_kind("RoomDefinition") {
            let Some(outline) = shapes::outline(&vertices(&r.props)) else { continue };
            let mut z = Zone::new(vec![outline], self.layers.copper());
            z.name.clone_from(&r.name);
            z.locked = r.props.yes("LOCKED");
            z.keepout = Some(Keepout::default());
            z.room = match &r.scopes[0] {
                Scope::Is(name, class) if name == "incomponentclass" => {
                    Some(Room::Class(self.classes.written(class).to_owned()))
                }
                _ => None,
            };
            rooms.push(z);
        }
        self.board.zones.extend(rooms);
    }

    pub fn finish_zones(&mut self) {
        // The first one poured wins where two overlap.
        let mut order: Vec<usize> = (0..self.poured.len()).collect();
        order.sort_by_key(|i| (self.pour_order[*i], *i));
        let count = order.len() as u32;
        for (place, i) in order.into_iter().enumerate() {
            self.board.zones[i].priority = count - place as u32;
        }
        // Planes inside of others cut a hole into those around them.
        let planes: Vec<Option<(Layer, PolySet)>> = self
            .board
            .zones
            .iter()
            .map(|z| {
                let layer = z.layers.iter().next()?;
                let plane = self.layers.planes().any(|(_, l)| l == layer)
                    && z.keepout.is_none()
                    && !z.teardrop;
                plane.then(|| (layer, shapes::area(&z.outline[0], &[])))
            })
            .collect();
        for (i, own) in planes.iter().enumerate() {
            let Some((layer, area)) = own else { continue };
            let size = area.area();
            let around = |o: &&Option<(Layer, PolySet)>| {
                let Some((l, other)) = o else { return false };
                l == layer && other.area() > size && {
                    let mut common = area.clone();
                    common.intersect(other);
                    common.area() > 0.5 * size
                }
            };
            self.board.zones[i].priority = planes.iter().filter(around).count() as u32;
        }
        let poured = std::mem::take(&mut self.poured);
        for (i, mut area) in poured.into_iter().enumerate() {
            area.simplify();
            area.fracture();
            let z = &mut self.board.zones[i];
            let Some(layer) = z.layers.iter().next() else { continue };
            z.fills = area.polygons.into_iter().map(|p| (layer, p.outline)).collect();
            if z.fills.is_empty() && planes[i].is_none() {
                let text = "Copper areas that were not poured. Pour them anew to fill them";
                self.report.item(Level::Info, text, z.name.as_str());
            }
        }
        for z in self.board.zones.iter_mut().filter(|z| z.teardrop) {
            // They lie under everything else, as they only add to a track.
            z.priority = count + 1;
        }
        if self.planes_poured {
            // Rings on planes would make larger holes in them than there were.
            let holes = self.board.footprints.iter_mut().flat_map(|f| &mut f.pads);
            holes
                .filter(|p| p.kind == PadKind::ThroughHole)
                .for_each(|p| p.unconnected = Unconnected::KeepEnds);
            self.board.vias.iter_mut().for_each(|v| v.unconnected = Unconnected::KeepEnds);
            let text = "Holes have no copper ring on inner layers where nothing connects to them, as Altium's planes have none";
            self.report.add(Level::Info, text);
        }
    }

    /// Joins the pieces of keepouts, which are often drawn with many lines, to whole areas.
    pub fn finish_keepouts(&mut self) {
        let mut rest = std::mem::take(&mut self.keepouts);
        while let Some(first) = rest.first() {
            let like = (first.owner, first.layers, first.forbids);
            let (same, others): (Vec<_>, Vec<_>) =
                rest.into_iter().partition(|k| (k.owner, k.layers, k.forbids) == like);
            rest = others;
            let mut area = PolySet::new();
            same.into_iter().for_each(|k| area.append(k.area));
            area.simplify();
            for p in &area.polygons {
                let mut z = Zone::new(outline::chains(p), like.1);
                // A part may lie in its own keepout.
                let own = PolySet { polygons: vec![p.clone()] };
                let holds_pads = match like.0 {
                    Owner::Board => false,
                    Owner::Part(i) => self.board.footprints[i].pads.iter().any(|q| {
                        let mut common = own.clone();
                        common.intersect(&q.copper.front().area(q.position, q.angle));
                        !common.is_empty()
                    }),
                };
                z.keepout = Some(Keepout {
                    tracks: like.2.tracks(),
                    vias: like.2.vias(),
                    pads: like.2.pads() && !holds_pads,
                    copper: like.2.copper(),
                    footprints: false,
                });
                match like.0 {
                    Owner::Board => self.board.zones.push(z),
                    Owner::Part(i) => self.board.footprints[i].zones.push(z),
                }
            }
        }
    }
}

/// The setting for a whole zone that suits both kinds of pads best: those with holes and those
/// without. Where they differ, pads say it themselves.
fn zone_connect([holes, others]: [Joint; 2]) -> Connect {
    match (holes.connect, others.connect) {
        (Connect::Thermal, Connect::Solid) => Connect::HolesThermal,
        (_, c) => c,
    }
}

impl Converter<'_> {
    /// How a zone takes in pads of a kind if they say nothing themselves.
    pub fn zone_joint(&self, hole: bool) -> Joint {
        let joints = [true, false].map(|h| self.usual_joint(h));
        let connect = match zone_connect(joints) {
            Connect::HolesThermal if hole => Connect::Thermal,
            Connect::HolesThermal => Connect::Solid,
            c => c,
        };
        let thermal = if joints[0].connect == Connect::Thermal { joints[0] } else { joints[1] };
        Joint { connect, ..thermal }
    }
}
