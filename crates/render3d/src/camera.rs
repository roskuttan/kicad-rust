use glam::{Mat3, Mat4, Vec2, Vec3, vec3};
use std::f32::consts::PI;

/// Half of what the camera sees from the top of the picture to the bottom, as a slope.
const OPENING: f32 = 0.25;

/// Looks at a point from some distance.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Camera {
    pub target: Vec3,
    pub distance: f32,
    /// Around the board's z axis.
    pub turn: f32,
    /// 0 looks straight at the front, and half a circle straight at the back.
    pub tilt: f32,
    /// Without perspective.
    pub is_flat: bool,
}

/// A straight line that starts at `from`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Ray {
    pub from: Vec3,
    pub way: Vec3,
}

impl Default for Camera {
    fn default() -> Camera {
        Camera { target: Vec3::ZERO, distance: 100.0, turn: 0.0, tilt: 0.0, is_flat: false }
    }
}

impl Camera {
    /// Its right, its up, and the way from the target to it.
    pub fn axes(&self) -> Mat3 {
        Mat3::from_rotation_z(self.turn) * Mat3::from_rotation_x(self.tilt)
    }

    /// Where it stands. Without perspective it is far away.
    pub fn eye(&self) -> Vec3 {
        let far = if self.is_flat { 1e3 } else { 1.0 };
        self.target + self.axes().z_axis * self.distance * far
    }

    /// The size of a pixel at a distance of 1, or at any distance if there is no perspective.
    pub fn pixel(&self, size: Vec2) -> f32 {
        2.0 * OPENING * if self.is_flat { self.distance } else { 1.0 } / size.y.max(1.0)
    }

    /// The size of a pixel at the target.
    pub fn pixel_at_target(&self, size: Vec2) -> f32 {
        2.0 * OPENING * self.distance / size.y.max(1.0)
    }

    /// From the board to the picture. Near things have a larger depth than far ones. `shift` moves
    /// the picture by parts of a pixel.
    pub fn clip(&self, size: Vec2, shift: Vec2) -> Mat4 {
        let axes = self.axes();
        let aspect = size.x.max(1.0) / size.y.max(1.0);
        let eye = self.target + axes.z_axis * self.distance;
        let turned = axes.transpose();
        let view = Mat4::from_mat3(turned) * Mat4::from_translation(-eye);
        let project = if self.is_flat {
            let (h, far) = (OPENING * self.distance, 1e4);
            Mat4::orthographic_rh(-h * aspect, h * aspect, -h, h, far, -far)
        } else {
            let near = (self.distance * 1e-3).clamp(1e-3, 0.1);
            Mat4::perspective_infinite_reverse_rh(2.0 * OPENING.atan(), aspect, near)
        };
        let shift = 2.0 * shift / size;
        Mat4::from_translation(vec3(shift.x, -shift.y, 0.0)) * project * view
    }

    /// Through a point of the picture, in pixels from the top left.
    pub fn ray(&self, at: Vec2, size: Vec2) -> Ray {
        let axes = self.axes();
        let from_middle = (at - size / 2.0) * vec2_flip() * 2.0 * OPENING / size.y.max(1.0);
        let aside = axes.x_axis * from_middle.x + axes.y_axis * from_middle.y;
        let eye = self.target + axes.z_axis * self.distance;
        if self.is_flat {
            let far = 1e3;
            return Ray {
                from: eye + aside * self.distance + axes.z_axis * far,
                way: -axes.z_axis,
            };
        }
        Ray { from: eye, way: (aside - axes.z_axis).normalize() }
    }

    /// By the way of the pointer, in pixels.
    pub fn orbit(&mut self, by: Vec2) {
        self.turn = (self.turn - by.x * 0.007).rem_euclid(2.0 * PI);
        self.tilt = (self.tilt - by.y * 0.007).clamp(0.0, PI);
    }

    pub fn pan(&mut self, by: Vec2, size: Vec2) {
        let axes = self.axes();
        let by = by * self.pixel_at_target(size);
        self.target -= axes.x_axis * by.x - axes.y_axis * by.y;
    }

    /// Brings the target to this height above the middle of the board, so that turning goes around
    /// what is seen there. The picture stays the same.
    pub fn land(&mut self, z: f32) {
        let away = self.axes().z_axis;
        let near = (self.target.z - z) / away.z;
        if away.z.abs() > 0.1 && (self.is_flat || near.abs() < 0.9 * self.distance) {
            self.target -= away * near;
            if !self.is_flat {
                self.distance += near;
            }
        }
    }

    /// Whether it sees the back of the board.
    pub fn is_behind(&self) -> bool {
        self.tilt > PI / 2.0
    }

    /// Goes nearer for a `factor` below 1. What is seen at `at` stays there, taken to lie on the
    /// board.
    pub fn zoom(&mut self, factor: f32, at: Vec2, size: Vec2) {
        let factor = factor.clamp(0.1 / self.distance, 5000.0 / self.distance);
        let ray = self.ray(at, size);
        // On the plane of the board, or if that is seen from the side, on one across the target.
        let along = -ray.from.z / ray.way.z;
        let is_near =
            along > 0.0 && (along * -ray.way.dot(self.axes().z_axis)) < 4.0 * self.distance;
        let steep = ray.way.z.abs() > 0.15;
        let point = if (is_near || self.is_flat) && steep {
            ray.from + ray.way * along
        } else {
            let away = self.axes().z_axis;
            let along = (self.target - ray.from).dot(away) / ray.way.dot(away);
            ray.from + ray.way * along
        };
        self.target = point + (self.target - point) * factor;
        self.distance *= factor;
    }

    /// Moves so that the whole box is seen, with a margin around it.
    pub fn fit(&mut self, min: Vec3, max: Vec3, size: Vec2) {
        let axes = self.axes();
        let up = OPENING * 0.92;
        let side = up * size.x.max(1.0) / size.y.max(1.0);
        let middle = (min + max) / 2.0;
        // How far the camera must be from the middle for each edge of the picture, if it stood
        // right above that edge.
        let depth = if self.is_flat { 0.0 } else { 1.0 };
        let mut edges = [f32::NEG_INFINITY; 4];
        for i in 0..8 {
            let pick = |bit: usize, a: f32, b: f32| if i >> bit & 1 == 0 { a } else { b };
            let c = vec3(pick(0, min.x, max.x), pick(1, min.y, max.y), pick(2, min.z, max.z));
            let c = axes.transpose() * (c - middle);
            let near = c.z * depth;
            let these = [c.x + side * near, side * near - c.x, c.y + up * near, up * near - c.y];
            edges = std::array::from_fn(|e| edges[e].max(these[e]));
        }
        let [right, left, top, bottom] = edges;
        self.distance = ((right + left) / (2.0 * side)).max((top + bottom) / (2.0 * up)).max(0.5);
        let aside = axes.x_axis * (right - left) + axes.y_axis * (top - bottom);
        self.target = middle + aside / 2.0;
    }

    /// The same from the other side, with left and right swapped.
    pub fn flipped(&self) -> Camera {
        let mut out =
            Camera { turn: (PI - self.turn).rem_euclid(2.0 * PI), tilt: PI - self.tilt, ..*self };
        out.target.z = -self.target.z;
        out
    }

    /// On the way from this one to another, `part` from 0 to 1.
    pub fn towards(&self, to: &Camera, part: f32) -> Camera {
        let mix = |a: f32, b: f32| a + (b - a) * part;
        // The shorter way around.
        let turn = (to.turn - self.turn + PI).rem_euclid(2.0 * PI) - PI;
        Camera {
            target: self.target.lerp(to.target, part),
            distance: mix(self.distance.ln(), to.distance.ln()).exp(),
            turn: (self.turn + turn * part).rem_euclid(2.0 * PI),
            tilt: mix(self.tilt, to.tilt),
            is_flat: to.is_flat,
        }
    }
}

fn vec2_flip() -> Vec2 {
    Vec2::new(1.0, -1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::vec2;

    const SIZE: Vec2 = Vec2::new(800.0, 600.0);

    /// Where a point is seen, in pixels.
    fn seen(c: &Camera, p: Vec3) -> Vec2 {
        let p = c.clip(SIZE, Vec2::ZERO).project_point3(p);
        vec2((p.x + 1.0) / 2.0 * SIZE.x, (1.0 - p.y) / 2.0 * SIZE.y)
    }

    fn some() -> [Camera; 3] {
        let c = Camera {
            target: vec3(3.0, -2.0, 0.5),
            distance: 50.0,
            turn: 0.7,
            tilt: 0.9,
            is_flat: false,
        };
        [c, Camera { is_flat: true, ..c }, Camera { tilt: 2.4, ..c }]
    }

    #[test]
    fn looks_down_at_first() {
        let c = Camera::default();
        assert!(seen(&c, Vec3::ZERO).abs_diff_eq(SIZE / 2.0, 1e-3));
        let p = seen(&c, vec3(1.0, 2.0, 0.0)) - SIZE / 2.0;
        assert!(p.x > 0.0 && p.y < 0.0);
        // From behind, up stays up and left becomes right.
        let p = seen(&c.flipped(), vec3(1.0, 2.0, 0.0)) - SIZE / 2.0;
        assert!(p.x < 0.0 && p.y < 0.0, "{p}");
    }

    #[test]
    fn rays_go_through_what_is_seen() {
        for c in some() {
            let ray = c.ray(vec2(200.0, 500.0), SIZE);
            let at = seen(&c, ray.from + ray.way * 40.0);
            assert!(at.abs_diff_eq(vec2(200.0, 500.0), 0.1), "{at}");
        }
    }

    #[test]
    fn keeps_what_is_pointed_at() {
        for mut c in some() {
            let at = vec2(300.0, 330.0);
            let ray = c.ray(at, SIZE);
            let p = ray.from - ray.way * (ray.from.z / ray.way.z);
            c.zoom(0.4, at, SIZE);
            assert!(seen(&c, p).abs_diff_eq(at, 0.1), "{}", seen(&c, p));
            let mut c = some()[0];
            let p = c.target;
            c.pan(vec2(30.0, -20.0), SIZE);
            assert!(seen(&c, p).abs_diff_eq(SIZE / 2.0 + vec2(30.0, -20.0), 0.1));
        }
    }

    #[test]
    fn lands_on_the_board() {
        for mut c in some() {
            let p = vec3(1.0, 5.0, 0.0);
            let before = seen(&c, p);
            c.land(0.8);
            assert!((c.target.z - 0.8).abs() < 1e-4 && seen(&c, p).abs_diff_eq(before, 0.1));
        }
    }

    #[test]
    fn fits_a_box() {
        let (min, max) = (vec3(-60.0, -10.0, -2.0), vec3(20.0, 30.0, 25.0));
        for mut c in some() {
            c.fit(min, max, SIZE);
            let at = (0..8).map(|i| {
                let pick = |b: i32| if i >> b & 1 == 0 { min } else { max };
                (seen(&c, vec3(pick(0).x, pick(1).y, pick(2).z)) - SIZE / 2.0) / (SIZE / 2.0)
            });
            let at: Vec<Vec2> = at.collect();
            let low = at.iter().copied().fold(Vec2::INFINITY, Vec2::min);
            let high = at.iter().copied().fold(Vec2::NEG_INFINITY, Vec2::max);
            assert!((high - low).max_element() > 1.83 && (high + low).abs().max_element() < 0.4);
            assert!(low.min_element() > -0.921 && high.max_element() < 0.921, "{low} {high}");
        }
    }
}
