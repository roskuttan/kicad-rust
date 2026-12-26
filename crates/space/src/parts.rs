//! Where the models of parts stand.

use crate::made::Plan;
use crate::{Finder, Place, flat};
use ecad_board::{Board, Footprint, Geometry, Layer, Shape};
use ecad_geom::{Pt, Rect, Vec2};
use ecad_sexpr::{Doc, NodeId};
use std::cell::LazyCell;
use std::collections::HashMap;
use std::path::PathBuf;

/// What holds a model.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Source {
    File(PathBuf),
    /// Stored inside the board, under this name. The other text changes with the content.
    Embedded(String, String),
    /// The program's own, by its number in [`ecad_models::built_in`].
    BuiltIn(usize),
    /// There is no model, so a body is made from this footprint. The text changes with it.
    Made(u32, String),
}

/// One model of a footprint.
#[derive(Clone, Debug)]
pub struct Part {
    /// Index into [`Board::footprints`].
    pub footprint: u32,
    /// `None` stands for all models of the footprint, if none was found.
    pub source: Option<Source>,
    /// From the model's coordinates to those of the space.
    pub place: Place,
    pub opacity: f32,
    pub room: Room,
    /// Marked as not to be fitted.
    pub is_left_out: bool,
    /// Nothing says how tall it is, so its body is an estimate.
    pub is_guess: bool,
}

/// A box to draw where a model is missing.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Room {
    /// From the footprint's coordinates to those of the space.
    pub place: Place,
    pub min: [f32; 3],
    pub max: [f32; 3],
}

pub fn parts(
    board: &Board,
    origin: Pt,
    thickness: f32,
    finder: &mut Finder,
) -> (Vec<Part>, Vec<String>) {
    let mut out = Vec::new();
    let mut missing = Vec::new();
    let mut known: HashMap<String, Option<Source>> = HashMap::new();
    let mut made: HashMap<String, u32> = HashMap::new();
    for (i, f) in board.footprints.iter().enumerate() {
        let place = footprint(f, origin, thickness);
        let models: Vec<Model> = f
            .others
            .iter()
            .filter(|(name, _)| name == "model")
            .filter_map(|(_, n)| Model::read(&board.doc, *n))
            .filter(|m| !m.hidden)
            .collect();
        let room = room(f, place);
        let plan = LazyCell::new(|| Plan::new(f, thickness));
        let part = |source: Option<Source>, place, opacity| Part {
            is_guess: matches!(source, Some(Source::Made(..)))
                && plan.as_ref().is_some_and(|p| p.is_guess()),
            footprint: i as u32,
            source,
            place,
            opacity,
            room,
            is_left_out: f.has_attribute("dnp"),
        };
        let before = out.len();
        let has_models = !models.is_empty();
        for m in models {
            let source = known.entry(m.name).or_insert_with_key(|name| {
                let found = finder.find(board, f.node, name);
                if found.is_none() {
                    missing.push(name.clone());
                }
                found
            });
            let is_better = || plan.as_ref().is_some_and(|p| p.is_better());
            if let Some(source) = source
                && !(matches!(source, Source::BuiltIn(_)) && is_better())
            {
                out.push(part(Some(source.clone()), place.after(&m.place), m.opacity));
            }
        }
        if out.len() == before {
            let key = plan.as_ref().map(|p| p.key());
            if key.is_some() || has_models {
                let source =
                    key.map(|k| Source::Made(*made.entry(k.clone()).or_insert(i as u32), k));
                out.push(part(source, place, 1.0));
            }
        }
    }
    (out, missing)
}

fn footprint(f: &Footprint, origin: Pt, thickness: f32) -> Place {
    let [x, y] = flat(f.transform.translate, origin);
    let turn = Place::turn(2, f.transform.rotate.0);
    if f.side == Layer::B_CU {
        let flip = Place::turn(1, 180.0).after(&Place::turn(2, 180.0));
        return Place::shift([x, y, -thickness / 2.0]).after(&turn).after(&flip);
    }
    Place::shift([x, y, thickness / 2.0]).after(&turn)
}

struct Model {
    name: String,
    place: Place,
    opacity: f32,
    hidden: bool,
}

impl Model {
    fn read(doc: &Doc, node: NodeId) -> Option<Model> {
        let name = doc.text(doc.arg(node, 0)?).into_owned();
        let number = |n: NodeId| doc.raw(n).trim_matches('"').parse::<f64>().ok();
        let vector = |name| {
            let xyz = doc.find(doc.find(node, name)?, "xyz")?;
            let part = |i| number(doc.arg(xyz, i)?);
            Some([part(0)?, part(1)?, part(2)?])
        };
        // Old files give inches.
        let inches = || vector("at").map(|v| v.map(|c| c * 25.4));
        let offset = vector("offset").or_else(inches).unwrap_or([0.0; 3]);
        let scale = vector("scale").unwrap_or([1.0; 3]);
        let [x, y, z] = vector("rotate").unwrap_or([0.0; 3]);
        let place = Place::shift(offset.map(|v| v as f32))
            .after(&Place::turn(2, -z))
            .after(&Place::turn(1, -y))
            .after(&Place::turn(0, -x))
            .after(&Place::scale(scale.map(|v| v as f32)));
        let opacity = doc.find(node, "opacity").and_then(|n| number(doc.arg(n, 0)?));
        let opacity = opacity.unwrap_or(1.0).clamp(0.0, 1.0) as f32;
        // `hide` alone in old files, `(hide yes)` in new ones.
        let hidden = doc.args(node).any(|a| doc.raw(a) == "hide")
            || doc
                .find(node, "hide")
                .is_some_and(|n| doc.arg(n, 0).is_none_or(|a| doc.raw(a) != "no"));
        Some(Model { name, place, opacity, hidden: hidden || opacity == 0.0 })
    }
}

/// A box around a drawing, without its pen. Not always the smallest.
pub fn reach(g: &Geometry) -> Rect {
    match g {
        Geometry::Line(a, b) => Rect::of([*a, *b]),
        Geometry::Rect { a, b, angle, .. } => {
            let d = *b - *a;
            let corners = [Vec2::new(d.x as f64, 0.0), d.vec(), Vec2::new(0.0, d.y as f64)];
            let corners = corners.map(|c| (a.vec() + c.rotated(*angle)).round());
            Rect::of(corners.into_iter().chain([*a]))
        }
        Geometry::Circle { center, radius } => Rect::of([*center]).grown(*radius),
        Geometry::Arc(a) => a.bounds(),
        Geometry::Polygon(c) => c.bounds(),
        Geometry::Bezier(p) => Rect::of(*p),
        Geometry::Ellipse { center, major, minor, .. } => {
            Rect::of([*center]).grown(*major.max(minor))
        }
    }
}

/// How large the part may be: as its body is drawn, or its courtyard, or around its pads.
pub(crate) fn room(f: &Footprint, place: Place) -> Room {
    let is_front = f.side != Layer::B_CU;
    let pick = |front, back| if is_front { front } else { back };
    let mut r = Rect::EMPTY;
    let on = |layer| f.shapes.iter().filter(move |s: &&Shape| s.layers.contains(layer));
    for layer in [pick(Layer::F_FAB, Layer::B_FAB), pick(Layer::F_COURTYARD, Layer::B_COURTYARD)] {
        for p in on(layer).map(|s| corners(reach(&s.geometry))) {
            p.into_iter().for_each(|p| r.add(f.transform.invert(p)));
        }
        if !r.is_empty() && r.min.x < r.max.x && r.min.y < r.max.y {
            break;
        }
        r = Rect::EMPTY;
    }
    if r.is_empty() {
        for p in &f.pads {
            let size = p.stack.on(f.side).size;
            let around = Rect::of([p.position]).grown(size.x.min(size.y) / 2);
            corners(around).into_iter().for_each(|p| r.add(f.transform.invert(p)));
        }
    }
    if r.is_empty() {
        r = Rect::of([Pt::default()]).grown(500_000);
    }
    let zero = Pt::default();
    let (a, b) = (flat(r.min, zero), flat(r.max, zero));
    // In the file, parts on the back are mirrored from top to bottom already.
    let (low, high) = if is_front { (b[1], a[1]) } else { (-a[1], -b[1]) };
    let height = (0.4 * (b[0] - a[0]).min(high - low)).clamp(0.3, 8.0);
    Room { place, min: [a[0], low, 0.0], max: [b[0], high, height] }
}

fn corners(r: Rect) -> [Pt; 4] {
    [r.min, Pt { x: r.max.x, y: r.min.y }, r.max, Pt { x: r.min.x, y: r.max.y }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Space;

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-4)
    }

    /// Numbers from KiCad's own order of turns and shifts.
    #[test]
    fn puts_models_on_both_sides() {
        let model = "(model \"kicad-embed://a.step\" (offset (xyz 1 2 0.5)) (scale (xyz 1 1 1)) \
                     (rotate (xyz 0 0 -90)))";
        let text = format!(
            "(kicad_pcb (version 20240108) (general (thickness 1.6)) (layers (0 \"F.Cu\" signal) \
             (2 \"B.Cu\" signal)) (gr_rect (start 0 0) (end 20 20) (stroke (width 0.1) (type \
             solid)) (layer \"Edge.Cuts\")) \
             (footprint \"a:b\" (layer \"F.Cu\") (at 15 10 90) {model}) \
             (footprint \"a:b\" (layer \"B.Cu\") (at 15 10) {model}) \
             (embedded_files (file (name \"a.step\") (type model) (checksum \"1\"))))"
        );
        let board = Board::parse(text).unwrap();
        let space = Space::new(&board, &mut Finder::default());
        let [front, back] = &space.parts[..] else { panic!("{:?}", space.parts) };
        assert_eq!(front.source, Some(Source::Embedded("a.step".into(), "1".into())));
        // The model's x points to y, and that to the left on a footprint turned by 90°.
        let p = front.place.point([1.0, 0.0, 0.0]);
        assert!(near(p, [5.0 - 2.0 - 1.0, 1.0, 0.8 + 0.5]), "{p:?}");
        let up = back.place.direction([0.0, 0.0, 1.0]);
        assert!(near(up, [0.0, 0.0, -1.0]), "{up:?}");
        // Ry(180°) · Rz(180°) keeps x and turns y and z around.
        let p = back.place.point([1.0, 0.0, 0.0]);
        assert!(near(p, [5.0 + 1.0, -2.0 - 1.0, -0.8 - 0.5]), "{p:?}");
    }

    #[test]
    fn makes_room_for_missing_models() {
        let board = Board::parse(
            "(kicad_pcb (version 20240108) (footprint \"a:b\" (layer \"F.Cu\") (at 5 5 90) \
             (fp_rect (start -2 -1) (end 2 1) (stroke (width 0.1) (type solid)) (layer \"F.Fab\")) \
             (model \"${NOWHERE}/x.step\") (model \"${NOWHERE}/y.step\" (hide yes))))",
        )
        .unwrap();
        let space = Space::new(&board, &mut Finder::default());
        assert_eq!(space.missing, ["${NOWHERE}/x.step"]);
        assert_eq!(space.parts.len(), 1);
        let room = space.parts[0].room;
        assert!(near(room.min, [-2.0, -1.0, 0.0]) && near(room.max, [2.0, 1.0, 0.8]), "{room:?}");
    }
}
