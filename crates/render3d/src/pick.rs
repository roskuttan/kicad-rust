//! Finds what the pointer is at.

use crate::Ray;
use ecad_space::{Part, Place, Shelf, Space};
use glam::{Mat3, Vec3};

/// What a ray meets first.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    /// A part, by its footprint.
    Part { footprint: u32, at: Vec3 },
    /// The face of the board, on the back or not.
    Board { at: Vec3, is_back: bool },
}

/// Asks the models themselves, so it needs no graphics card.
pub struct Picker<'a> {
    pub space: &'a Space,
    pub shelf: &'a Shelf,
}

impl Picker<'_> {
    /// A box around the board and the models that are there.
    pub fn bounds(&self) -> [Vec3; 2] {
        let half = self.space.body.thickness / 2.0;
        let [min, max] = self.space.body.bounds;
        let board = [Vec3::new(min[0], min[1], -half), Vec3::new(max[0], max[1], half)];
        self.space.parts.iter().filter_map(|p| self.model(p)).fold(board, around)
    }

    /// A box around the models of a footprint, or around the room that it takes without them.
    pub fn part(&self, footprint: u32) -> Option<[Vec3; 2]> {
        let own = || self.space.parts.iter().filter(move |p| p.footprint == footprint);
        let models = own().filter_map(|p| self.model(p)).reduce(around);
        models.or_else(|| own().next().map(|p| turned(&p.room.place, [p.room.min, p.room.max])))
    }

    fn model(&self, p: &Part) -> Option<[Vec3; 2]> {
        let solid = self.shelf.get(p.source.as_ref()?)??;
        Some(turned(&p.place, solid.bounds()?))
    }

    /// `left_out` also finds parts that are not to be fitted.
    pub fn hit(&self, ray: &Ray, parts: bool, left_out: bool) -> Option<Hit> {
        let (mut nearest, mut out) = match self.board(ray) {
            Some((along, at, is_back)) => (along, Some(Hit::Board { at, is_back })),
            None => (f32::INFINITY, None),
        };
        // The boxes that it goes through, the nearest first. Most models behind the first need no
        // closer look then.
        let mut boxes: Vec<(f32, &Part, Vec3, Vec3)> = Vec::new();
        for p in self.space.parts.iter().filter(|p| parts && (left_out || !p.is_left_out)) {
            let solid = p.source.as_ref().and_then(|s| self.shelf.get(s)).flatten();
            let (place, ends) = match solid {
                Some(solid) => (&p.place, solid.bounds()),
                None => (&p.room.place, Some([p.room.min, p.room.max])),
            };
            let Some(((from, way), [min, max])) = inside(place, ray).zip(ends) else { continue };
            if let Some(along) = through(from, way, min.into(), max.into()) {
                boxes.push((along, p, from, way));
            }
        }
        boxes.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (along, p, from, way) in boxes {
            if along >= nearest {
                break;
            }
            let solid = p.source.as_ref().and_then(|s| self.shelf.get(s)).flatten();
            let along = match solid {
                Some(solid) => solid
                    .pieces
                    .iter()
                    .flat_map(|piece| {
                        piece.triangles.iter().filter_map(move |t| {
                            let t = t.map(|i| Vec3::from_array(piece.points[i as usize]));
                            triangle(from, way, t)
                        })
                    })
                    .fold(nearest, f32::min),
                None => along,
            };
            if along < nearest {
                nearest = along;
                out = Some(Hit::Part { footprint: p.footprint, at: ray.from + ray.way * along });
            }
        }
        out
    }

    fn board(&self, ray: &Ray) -> Option<(f32, Vec3, bool)> {
        let half = self.space.body.thickness / 2.0;
        let is_back = ray.way.z > 0.0;
        let z = if is_back { -half } else { half };
        let along = (z - ray.from.z) / ray.way.z;
        let at = ray.from + ray.way * along;
        let [min, max] = self.space.body.bounds;
        let on =
            along > 0.0 && (min[0]..=max[0]).contains(&at.x) && (min[1]..=max[1]).contains(&at.y);
        on.then_some((along, at, is_back))
    }
}

fn around(a: [Vec3; 2], b: [Vec3; 2]) -> [Vec3; 2] {
    [a[0].min(b[0]), a[1].max(b[1])]
}

/// A box around a box that is turned.
fn turned(place: &Place, ends: [[f32; 3]; 2]) -> [Vec3; 2] {
    let corner = |i: usize| place.point(std::array::from_fn(|k| ends[i >> k & 1][k]));
    let corners = (0..8).map(|i| Vec3::from_array(corner(i)));
    corners.fold([Vec3::INFINITY, Vec3::NEG_INFINITY], |b, c| around(b, [c, c]))
}

/// The ray as a model sees it. Lengths along it stay the same.
fn inside(place: &Place, ray: &Ray) -> Option<(Vec3, Vec3)> {
    let axes = Mat3::from_cols_array_2d(&place.axes);
    if axes.determinant() == 0.0 {
        return None;
    }
    let back = axes.inverse();
    Some((back * (ray.from - Vec3::from_array(place.origin)), back * ray.way))
}

/// How far it is to a box.
fn through(from: Vec3, way: Vec3, min: Vec3, max: Vec3) -> Option<f32> {
    let (a, b) = ((min - from) / way, (max - from) / way);
    // Along a side of a flat box both can be no number at all, and `min` takes the other then.
    let (near, far) = (a.min(b).max_element(), a.max(b).min_element());
    (near <= far && far >= 0.0).then_some(near.max(0.0))
}

fn triangle(from: Vec3, way: Vec3, [a, b, c]: [Vec3; 3]) -> Option<f32> {
    let (u, v) = (b - a, c - a);
    let p = way.cross(v);
    let size = u.dot(p);
    if size == 0.0 {
        return None;
    }
    let t = from - a;
    let x = t.dot(p) / size;
    let q = t.cross(u);
    let y = way.dot(q) / size;
    let along = v.dot(q) / size;
    (x >= 0.0 && y >= 0.0 && x + y <= 1.0 && along > 0.0).then_some(along)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Camera;
    use ecad_board::Board;
    use ecad_compute::{Choice, Compute};
    use ecad_space::Finder;
    use glam::{Vec2, vec3};

    #[test]
    fn finds_parts_and_the_board() {
        let board = Board::parse(
            "(kicad_pcb (version 20240108) (general (thickness 1.6)) (gr_rect (start 0 0) (end 40 \
             20) (stroke (width 0.1) (type solid)) (layer \"Edge.Cuts\")) (footprint \"a:b\" \
             (layer \"F.Cu\") (at 30 10) (fp_rect (start -2 -1) (end 2 1) (stroke (width 0.1) \
             (type solid)) (layer \"F.Fab\")) (model \"nowhere.step\")))",
        )
        .unwrap();
        let space = Space::new(&board, &mut Finder::default());
        let shelf = Shelf::new(None, Compute::new(Choice::default()), || {});
        let picker = Picker { space: &space, shelf: &shelf };
        let size = Vec2::new(400.0, 200.0);
        let mut camera = Camera::default();
        camera.fit(vec3(-20.0, -10.0, -0.8), vec3(20.0, 10.0, 0.8), size);
        let look = |c: &Camera, x: f32| {
            let mm = c.pixel_at_target(size);
            picker.hit(&c.ray(Vec2::new(200.0 + x / mm, 100.0), size), true, true)
        };
        match look(&camera, 10.0) {
            Some(Hit::Part { footprint: 0, at }) => assert!((at.z - 1.6).abs() < 1e-3, "{at}"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(look(&camera, -10.0), Some(Hit::Board { is_back: false, .. })));
        assert!(matches!(look(&camera.flipped(), -10.0), Some(Hit::Board { is_back: true, .. })));
        assert_eq!(look(&camera, 30.0), None);
    }

    #[test]
    fn meets_triangles() {
        let t = [vec3(0.0, 0.0, 1.0), vec3(1.0, 0.0, 1.0), vec3(0.0, 1.0, 1.0)];
        assert_eq!(triangle(vec3(0.2, 0.2, 3.0), -Vec3::Z, t), Some(2.0));
        assert_eq!(triangle(vec3(0.8, 0.8, 3.0), -Vec3::Z, t), None);
        assert_eq!(triangle(vec3(0.2, 0.2, 3.0), Vec3::Z, t), None);
    }
}
