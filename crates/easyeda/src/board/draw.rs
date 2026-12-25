//! Lines and areas without a net of their own.

use super::Converter;
use super::layers::number;
use crate::path::{Path, area};
use crate::record::{Origin, Record, number as read_number};
use ecad_geom::{Angle, Fill, Geometry, Nm, Pt, pt};
use ecad_import::board::{Drawing, Layer};
use ecad_import::{Level, geometry_bounds, outline};
use ecad_poly::PolySet;
use serde_json::Value;

/// The width of lines that have none, and of the outlines of bodies.
pub const THIN: Nm = 100_000;

/// The lines of a `TRACK` or an `ARC`.
pub fn lines(r: &Record, origin: Origin) -> Vec<Geometry> {
    if r.kind() == "TRACK" {
        let points = Path::points(r.text(4));
        let place = |p: &ecad_geom::Vec2| origin.place(p.x, p.y);
        return points
            .windows(2)
            .map(|p| Geometry::Line(place(&p[0]), place(&p[1])))
            .filter(|g| !matches!(g, Geometry::Line(a, b) if a == b))
            .collect();
    }
    let width = r.length(1).unwrap_or(0);
    whole_circle(Path::read(r.text(4)).lines(origin), width)
}

/// Whole circles are drawn as arcs that nearly come round.
pub fn whole_circle(all: Vec<Geometry>, width: Nm) -> Vec<Geometry> {
    if let [Geometry::Arc(a)] = all[..]
        && a.start.distance(a.end) <= f64::from(width.max(THIN)) / 2.0
        && let Some(c) = a.circle()
        && a.mid.distance(a.start) > c.radius
    {
        return vec![Geometry::Circle { center: c.center.round(), radius: c.radius.round() as Nm }];
    }
    all
}

/// An area as drawings.
pub fn solid(area: &PolySet, layer: Layer) -> impl Iterator<Item = Drawing> {
    area.polygons.iter().flat_map(move |p| outline::solid(p, layer))
}

/// The outlines of an area as thin lines.
pub fn rims(area: &PolySet, layer: Layer) -> impl Iterator<Item = Drawing> {
    let chain = |r: &Vec<Pt>| ecad_geom::Chain::from_points(r.clone());
    area.rings().map(move |r| Drawing::line(Geometry::Polygon(chain(r)), THIN, layer))
}

/// Whether something lies where a board can be. Some files have lines that lie metres away, by
/// mistake.
pub fn is_near(g: &Geometry) -> bool {
    const FAR: Nm = 1_500_000_000;
    let b = geometry_bounds(g);
    [b.min.x, b.min.y, b.max.x, b.max.y].iter().all(|v| (-FAR..=FAR).contains(v))
}

impl<'a> Converter<'a> {
    /// A line of the file as drawings, in places of the board. `line` is the whole of it.
    pub fn draw(&mut self, r: &Record<'a>, line: &'a str) -> Vec<Drawing> {
        let mut all = self.shapes(r, line);
        let count = all.len();
        all.retain(|d| is_near(&d.geometry));
        if all.len() < count {
            let text = "Lines that lie more than a metre away from the board";
            self.report.item(Level::Lost, text, r.kind());
        }
        all
    }

    fn shapes(&mut self, r: &Record<'a>, line: &'a str) -> Vec<Drawing> {
        let pen = |at: usize| r.length(at).filter(|w| *w > 0);
        match r.kind() {
            "TRACK" | "ARC" => {
                let (layers, net) = (self.on(r, 2), self.net(r.text(3)));
                let width = pen(1).unwrap_or(THIN);
                let mut out = Vec::new();
                for g in lines(r, self.origin) {
                    let one = |l: &Layer| Drawing { net, ..Drawing::line(g.clone(), width, *l) };
                    out.extend(layers.iter().map(one));
                }
                out
            }
            "CIRCLE" => {
                let (layers, net) = (self.on(r, 5), self.net(r.text(8)));
                let radius = r.length(3).unwrap_or(0).max(0);
                let circle = |radius| Geometry::Circle { center: self.origin.at(r, 1), radius };
                let one = |l: Layer| {
                    let d = match pen(4) {
                        // The line reaches over the middle.
                        Some(w) if w / 2 >= radius => Drawing::filled(circle(radius + w / 2), l),
                        Some(w) => Drawing::line(circle(radius), w, l),
                        None => Drawing::line(circle(radius), THIN, l),
                    };
                    Drawing { net, ..d }
                };
                if radius == 0 && pen(4).is_none() {
                    return Vec::new();
                }
                layers.into_iter().map(one).collect()
            }
            "RECT" => {
                let (layers, net) = (self.on(r, 5), self.net(r.text(11)));
                let a = self.origin.at(r, 1);
                let size = pt(r.length(3).unwrap_or(0), r.length(4).unwrap_or(0));
                let shape = Geometry::Rect { a, b: a + size, radius: 0, angle: Angle::ZERO };
                let one = |l: Layer| {
                    // Old files do not say it, and rectangles were filled then.
                    let solid = !matches!(r.text(9), "none" | "0") && l != Layer::EDGE;
                    let (width, fill) =
                        if solid { (0, Fill::Solid) } else { (pen(8).unwrap_or(THIN), Fill::None) };
                    Drawing { net, fill, ..Drawing::line(shape.clone(), width, l) }
                };
                layers.into_iter().map(one).collect()
            }
            "SOLIDREGION" => self.solid_region(r),
            "SVGNODE" => self.picture(line.split_once('~').map_or("", |(_, json)| json)),
            "DIMENSION" => {
                let width = pen(7).unwrap_or(THIN);
                let mut out = Vec::new();
                for l in self.on(r, 1) {
                    let l = if l == Layer::EDGE { Layer::DWGS } else { l };
                    let all = Path::read(r.text(2)).lines(self.origin);
                    out.extend(all.into_iter().map(|g| Drawing::line(g, width, l)));
                }
                let text = "Dimensions became lines, which do not follow what they measure";
                self.report.add(Level::Changed, text);
                out
            }
            kind => {
                *self.unknown.entry(kind.to_owned()).or_default() += 1;
                Vec::new()
            }
        }
    }

    fn solid_region(&mut self, r: &Record<'a>) -> Vec<Drawing> {
        let path = Path::read(r.text(3));
        let layer: u32 = r.text(1).parse().unwrap_or(0);
        let kind = r.text(4).to_ascii_lowercase();
        if layer == number::MULTI || kind == "npth" {
            // The board is cut out here.
            let runs = path.runs.iter().map(|run| {
                let closed = crate::path::Run { closed: true, ..run.clone() };
                Path { runs: vec![closed] }.lines(self.origin)
            });
            return runs.flatten().map(|g| Drawing::line(g, THIN, Layer::EDGE)).collect();
        }
        let area = path.area(self.origin);
        let net = self.net(r.text(2));
        let mut out = Vec::new();
        for l in self.on(r, 1) {
            if matches!(layer, number::BODY | number::LEADS | number::MARKS) || l == Layer::EDGE {
                out.extend(rims(&area, l));
            } else if kind == "cutout" {
                let text = "Areas that are cut out of drawings";
                self.report.item(Level::Lost, text, l.name());
            } else {
                out.extend(solid(&area, l).map(|d| Drawing { net, ..d }));
            }
        }
        out
    }

    /// A picture that was brought in from elsewhere.
    fn picture(&mut self, json: &str) -> Vec<Drawing> {
        let Ok(node) = serde_json::from_str::<Value>(json) else {
            *self.unknown.entry("SVGNODE".to_owned()).or_default() += 1;
            return Vec::new();
        };
        let layer = match &node["layerid"] {
            Value::String(s) => s.parse().unwrap_or(0),
            v => v.as_u64().unwrap_or(0) as u32,
        };
        if layer == number::MODEL {
            return Vec::new();
        }
        let mut out = Vec::new();
        let layers = self.layers.all(layer);
        self.picture_node(&node, &layers, &mut out);
        if out.is_empty() {
            *self.unknown.entry("SVGNODE".to_owned()).or_default() += 1;
        }
        out
    }

    fn picture_node(&mut self, node: &Value, layers: &[Layer], out: &mut Vec<Drawing>) {
        let attribute = |k: &str| node["attrs"][k].as_str().unwrap_or("").trim();
        let shape = match node["nodeName"].as_str().unwrap_or("") {
            "path" => Path::read(attribute("d")),
            "polygon" | "polyline" => Path::read(attribute("points")),
            _ => Path::default(),
        };
        let pen = read_number(attribute("stroke-width")).map(crate::record::length);
        let drawn = !matches!(attribute("stroke"), "" | "none") && pen.is_some_and(|w| w > 0);
        if !shape.runs.is_empty() {
            let area = if attribute("fill-rule") == "nonzero" {
                let mut all = PolySet::new();
                let rings = shape.outlines(self.origin);
                rings.iter().for_each(|c| all.append(area([c.flat(5_000.0)])));
                all.simplify();
                all
            } else {
                shape.area(self.origin)
            };
            for l in layers {
                if attribute("fill") != "none" {
                    out.extend(solid(&area, *l));
                }
                if drawn {
                    let line = |g| Drawing::line(g, pen.unwrap_or(THIN), *l);
                    out.extend(shape.lines(self.origin).into_iter().map(line));
                }
            }
        }
        for child in node["childNodes"].as_array().into_iter().flatten() {
            self.picture_node(child, layers, out);
        }
    }
}

/// An arc drawn as a circle would lose its gap, so only nearly closed ones become one.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arcs_that_come_round() {
        let zero = Origin { x: 4000.0, y: 3000.0 };
        let r = Record::new(
            "ARC~0.4724~4~~M 4086 3114.7873 A 21.2598 21.2598 0 1 1 4086.0519 3114.7872~~g~0",
        );
        assert!(matches!(lines(&r, zero)[..], [Geometry::Circle { radius: 5_399_989, .. }]));
        let r = Record::new("ARC~1~3~~M 4049.5 3456 A 70 70 0 1 0 3985 3456~~g~0");
        assert!(matches!(lines(&r, zero)[..], [Geometry::Arc(_)]));
    }
}
