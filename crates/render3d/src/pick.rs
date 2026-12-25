//! Finds what the pointer is at.

use crate::Ray;
use ecad_space::{Place, Shelf, Space};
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
    /// `left_out` also finds parts that are not to be fitted.
    pub fn hit(&self, ray: &Ray, parts: bool, left_out: bool) -> Option<Hit> {
        let (mut nearest, mut out) = match self.board(ray) {
            Some((along, at, is_back)) => (along, Some(Hit::Board { at, is_back })),
            None => (f32::INFINITY, None),
        };
        for p in self.space.parts.iter().filter(|p| parts && (left_out || !p.is_left_out)) {
            let solid = p.source.as_ref().and_then(|s| self.shelf.get(s)).flatten();
            let along = match solid {
                Some(solid) => {
                    let Some((from, way)) = inside(&p.place, ray) else { continue };
                    let Some([min, max]) = solid.bounds() else { continue };
                    if !through(from, way, min.into(), max.into()).is_some_and(|a| a < nearest) {
                        continue;
                    }
                    let mut first = nearest;
                    for piece in &solid.pieces {
                        for t in &piece.triangles {
                            let t = t.map(|i| Vec3::from_array(piece.points[i as usize]));
                            first = first.min(triangle(from, way, t).unwrap_or(first));
                        }
                    }
                    first
                }
                None => {
                    let Some((from, way)) = inside(&p.room.place, ray) else { continue };
                    let along = through(from, way, p.room.min.into(), p.room.max.into());
                    along.unwrap_or(f32::INFINITY)
                }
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
        let shelf = Shelf::new(None, || {});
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
