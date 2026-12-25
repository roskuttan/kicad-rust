use super::parts::hidden;
use super::{Converter, angle};
use crate::props::Props;
use crate::records;
use ecad_geom::{Pt, pt};
use ecad_import::Level;
use ecad_import::board::{Footprint, Model};
use ecad_import::models::{Body, Shape, Tilt};
use ecad_poly::PolySet;
use std::collections::BTreeMap;

/// Kinds of bodies.
mod kind {
    pub const EXTRUDED: i64 = 0;
    pub const CYLINDER: i64 = 2;
    pub const SPHERE: i64 = 3;
}

fn mm(p: &Props, key: &str) -> f64 {
    f64::from(p.length(key).unwrap_or(0)) / 1e6
}

/// Altium has blue in front.
fn color(p: &Props) -> [f64; 3] {
    let c = p.int("BODYCOLOR3D").filter(|c| *c >= 0).unwrap_or(0x80_80_80);
    [c, c >> 8, c >> 16].map(|c| (c & 0xFF) as f64 / 255.0)
}

fn position(p: &Props) -> Pt {
    pt(p.length("MODEL.2D.X").unwrap_or(0), -p.length("MODEL.2D.Y").unwrap_or(0))
}

/// Between -180 and 180 degrees.
fn turn(degrees: f64) -> f64 {
    let a = angle(degrees).0;
    if a > 180.0 { a - 360.0 } else { a }
}

impl Converter<'_> {
    pub fn read_bodies(&mut self) {
        // Those with a shape of their own become one model for each part, side and opacity.
        let mut shaped: BTreeMap<(Option<usize>, bool, i64), Vec<&records::Body>> = BTreeMap::new();
        for b in &self.doc.bodies {
            let part = b.component.filter(|c| *c < self.doc.components.len());
            let below = b.props.int("BODYPROJECTION") == Some(1);
            let opacity = b.props.number("BODYOPACITY3D").unwrap_or(1.0).clamp(0.0, 1.0);
            let kind = b.props.int("MODEL.MODELTYPE").unwrap_or(1);
            if matches!(kind, kind::EXTRUDED | kind::CYLINDER | kind::SPHERE) {
                let key = (part, below, (opacity * 1000.0) as i64);
                shaped.entry(key).or_default().push(b);
            } else {
                self.read_model(&b.props, part, below, opacity);
            }
        }
        for ((part, below, opacity), bodies) in shaped {
            let at = match part {
                Some(i) => i,
                None => self.body_part("Body", position(&bodies[0].props), below),
            };
            let solids: Vec<Body> =
                bodies.iter().filter_map(|b| self.solid(b, at, below)).collect();
            if solids.is_empty() {
                if part.is_none() {
                    self.board.footprints.pop();
                    self.links.pop();
                }
                continue;
            }
            let file = self.models.make(&self.board.footprints[at].name, solids);
            self.board.footprints[at].models.push(Model {
                file,
                offset: [0.0; 3],
                rotate: [0.0; 3],
                scale: [1.0; 3],
                opacity: opacity as f64 / 1000.0,
            });
        }
    }

    /// A body with a shape of its own as it stands on its part.
    fn solid(&self, b: &records::Body, part: usize, below: bool) -> Option<Body> {
        let p = &b.props;
        let f = &self.board.footprints[part];
        let thickness = f64::from(self.board.thickness) / 1e6;
        // On the other side of the board from where the part is.
        let other = below != f.back;
        let place = |at: Pt| {
            let p = f.local(at);
            [f64::from(p.x) / 1e6, if f.back { f64::from(p.y) } else { -f64::from(p.y) } / 1e6]
        };
        let height = |a: f64, b: f64| match other {
            true => (-thickness - b, -thickness - a),
            false => (a, b),
        };
        let center = place(position(p));
        let standoff = mm(p, "STANDOFFHEIGHT");
        let color = color(p);
        let shape = match p.int("MODEL.MODELTYPE") {
            Some(kind::EXTRUDED) => {
                let (bottom, top) =
                    height(mm(p, "MODEL.EXTRUDED.MINZ"), mm(p, "MODEL.EXTRUDED.MAXZ"));
                let mut area = PolySet::new();
                area.push(b.outline.clone());
                // Several outlines come as one that goes from one to the next and back.
                area.simplify();
                area.map(|p| {
                    let p = f.local(p);
                    if f.back { pt(p.x, -p.y) } else { p }
                });
                Body::prism(&area, bottom, top, color)?.shape
            }
            Some(kind::CYLINDER) => {
                let radius = mm(p, "MODEL.CYLINDER.RADIUS");
                let (bottom, top) = height(standoff, standoff + mm(p, "MODEL.CYLINDER.HEIGHT"));
                if radius <= 0.0 || top <= bottom {
                    return None;
                }
                Shape::Cylinder { center, radius, bottom, top }
            }
            _ => {
                let radius = mm(p, "MODEL.SPHERE.RADIUS");
                if radius <= 0.0 {
                    return None;
                }
                let (z, _) = height(standoff + radius, standoff + radius);
                Shape::Sphere { center: [center[0], center[1], z], radius }
            }
        };
        let [x, y] = ["X", "Y"].map(|a| turn(p.number(&format!("MODEL.3D.ROT{a}")).unwrap_or(0.0)));
        let tilt = (x != 0.0 || y != 0.0).then(|| {
            let (z, _) = height(mm(p, "MODEL.3D.DZ"), mm(p, "MODEL.3D.DZ"));
            Tilt { about: [center[0], center[1], z], x: if other { -x } else { x }, y }
        });
        Some(Body { shape, color, tilt })
    }

    /// A body that shows a model from a file.
    fn read_model(&mut self, p: &Props, part: Option<usize>, below: bool, opacity: f64) {
        let id = p.text("MODELID");
        let known = self.doc.models.iter().find(|m| m.0.text("ID") == id);
        let name = [p.text("MODEL.NAME"), known.map_or("", |m| m.0.text("NAME"))]
            .into_iter()
            .find(|n| !n.trim().is_empty())
            .unwrap_or("model.step")
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or_default()
            .to_owned();
        let owner = part.map_or("the board", |i| self.board.footprints[i].reference());
        let what = format!("{name} of {owner}");
        let Some(content) = known.and_then(|m| m.1.as_ref()) else {
            let text = "3D models that are not in the board's file, only linked";
            self.report.item(Level::Lost, text, what);
            return;
        };
        let begin = content.iter().position(|c| !c.is_ascii_whitespace()).unwrap_or(0);
        if !content[begin..].starts_with(b"ISO-10303-21") {
            let text = "3D models in a format other than STEP";
            self.report.item(Level::Lost, text, what);
            return;
        }
        // The end of the name tells the format.
        let lower = name.to_ascii_lowercase();
        let name = match lower.ends_with(".step") || lower.ends_with(".stp") {
            true => name,
            false => format!("{name}.step"),
        };
        let file = self.models.add(&name, content.clone());
        let at = part.unwrap_or_else(|| self.body_part(&name, position(p), below));
        let f = &mut self.board.footprints[at];

        let near = f.local(position(p));
        let mut offset = [
            f64::from(near.x) / 1e6,
            if f.back { f64::from(near.y) } else { -f64::from(near.y) } / 1e6,
            mm(p, "MODEL.3D.DZ"),
        ];
        let [mut x, y, mut z] =
            ["X", "Y", "Z"].map(|a| p.number(&format!("MODEL.3D.ROT{a}")).unwrap_or(0.0));
        if below != f.back {
            x += 180.0;
            z = -z;
            offset[2] = -f64::from(self.board.thickness) / 1e6 - offset[2];
        }
        // KiCad turns models the other way round, and those on the back are seen from below.
        let flat = p.number("MODEL.2D.ROTATION").unwrap_or(0.0);
        let own = if f.back { flat - f.angle.0 } else { f.angle.0 - flat };
        let rotate = [-x, -y, own - z].map(turn);
        f.models.push(Model { file, offset, rotate, scale: [1.0; 3], opacity });
    }

    /// Only parts have models here, so bodies that belong to none get one.
    fn body_part(&mut self, name: &str, position: Pt, back: bool) -> usize {
        let name = name.rsplit_once('.').map_or(name, |n| n.0);
        let taken = |n: &str| self.board.footprints.iter().any(|f| f.reference() == n);
        let reference = (1..).map(|i| format!("BODY{i}")).find(|n| !taken(n)).unwrap_or_default();
        self.board.footprints.push(Footprint {
            key: format!("body {}", self.board.footprints.len()),
            name: name.to_owned(),
            position,
            back,
            fields: vec![hidden("Reference", reference, back), hidden("Value", name, back)],
            board_only: true,
            not_in_bom: true,
            not_in_positions: true,
            ..Footprint::default()
        });
        self.links.push(Default::default());
        self.board.footprints.len() - 1
    }
}
