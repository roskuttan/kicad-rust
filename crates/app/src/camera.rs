//! Where on the board we look, and how the view moves there.

use ecad_geom::{Rect, round};
use ecad_render::View;

/// Pixels per nanometre at the closest zoom: 100 pixels for a micrometre.
const CLOSEST: f64 = 0.1;
const FARTHEST: f64 = 1e-7;
/// How fast a zoom step settles, per second.
const ZOOM_RATE: f64 = 28.0;
const FLIGHT: f64 = 0.28;

/// A point on screen in pixels, or on the board in nanometres.
pub type Point = [f64; 2];

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pose {
    center: Point,
    scale: f64,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Motion {
    Still,
    /// Zooms while `board` stays under `screen`.
    Zoom {
        screen: Point,
        board: Point,
        scale: f64,
    },
    Flight {
        from: Pose,
        to: Pose,
        time: f64,
    },
}

/// Room at the edges of the window that panels cover: left, top, right, bottom.
pub type Insets = [f64; 4];

#[derive(Clone, Debug)]
pub struct Camera {
    pose: Pose,
    flipped: bool,
    size: Point,
    motion: Motion,
}

impl Camera {
    pub fn new(size: Point) -> Camera {
        let pose = Pose { center: [0.0; 2], scale: 1e-5 };
        Camera { pose, flipped: false, size, motion: Motion::Still }
    }

    pub fn size(&self) -> Point {
        self.size
    }

    pub fn resize(&mut self, size: Point) {
        self.size = [size[0].max(1.0), size[1].max(1.0)];
    }

    /// Pixels per nanometre.
    pub fn scale(&self) -> f64 {
        self.pose.scale
    }

    pub fn flipped(&self) -> bool {
        self.flipped
    }

    pub fn moving(&self) -> bool {
        self.motion != Motion::Still
    }

    /// -1 when seen from the back, else 1.
    pub fn side(&self) -> f64 {
        if self.flipped { -1.0 } else { 1.0 }
    }

    pub fn to_board(&self, screen: Point) -> Point {
        let Pose { center, scale } = self.pose;
        [
            center[0] + (screen[0] - self.size[0] / 2.0) / scale * self.side(),
            center[1] + (screen[1] - self.size[1] / 2.0) / scale,
        ]
    }

    pub fn to_screen(&self, board: Point) -> Point {
        let Pose { center, scale } = self.pose;
        [
            (board[0] - center[0]) * scale * self.side() + self.size[0] / 2.0,
            (board[1] - center[1]) * scale + self.size[1] / 2.0,
        ]
    }

    /// Moves the board by this many pixels.
    pub fn pan(&mut self, by: Point) {
        match &mut self.motion {
            Motion::Zoom { screen, .. } => *screen = [screen[0] + by[0], screen[1] + by[1]],
            _ => self.motion = Motion::Still,
        }
        self.pose.center[0] -= by[0] / self.pose.scale * self.side();
        self.pose.center[1] -= by[1] / self.pose.scale;
    }

    /// Zooms by `factor` around a point on screen, in a short glide.
    pub fn zoom(&mut self, factor: f64, screen: Point) {
        let goal = match self.motion {
            Motion::Zoom { scale, .. } => scale,
            _ => self.pose.scale,
        };
        let scale = (goal * factor).clamp(FARTHEST, CLOSEST);
        self.motion = Motion::Zoom { screen, board: self.to_board(screen), scale };
    }

    /// Zooms at once, for fingers on a touchpad, which already move smoothly.
    pub fn zoom_now(&mut self, factor: f64, screen: Point) {
        let board = self.to_board(screen);
        self.motion = Motion::Still;
        self.pose.scale = (self.pose.scale * factor).clamp(FARTHEST, CLOSEST);
        self.hold(board, screen);
    }

    /// Puts a board point under a point on screen.
    fn hold(&mut self, board: Point, screen: Point) {
        let now = self.to_board(screen);
        self.pose.center[0] += board[0] - now[0];
        self.pose.center[1] += board[1] - now[1];
    }

    /// Turns the board over, around the middle of the view.
    pub fn flip(&mut self) {
        self.flipped = !self.flipped;
        self.motion = Motion::Still;
    }

    fn pose_for(&self, area: Rect, insets: Insets, closest: f64) -> Option<Pose> {
        if area.is_empty() {
            return None;
        }
        let [left, top, right, bottom] = insets;
        let room = [
            (self.size[0] - left - right).max(self.size[0] * 0.2),
            (self.size[1] - top - bottom).max(self.size[1] * 0.2),
        ];
        let (w, h) = area.size();
        let scale = 0.94 * (room[0] / w.max(1) as f64).min(room[1] / h.max(1) as f64);
        let scale = scale.min(closest).clamp(FARTHEST, CLOSEST);
        let mid = |a: i32, b: i32| (a as f64 + b as f64) / 2.0;
        let center = [
            mid(area.min.x, area.max.x) - (left - right) / 2.0 / scale * self.side(),
            mid(area.min.y, area.max.y) - (top - bottom) / 2.0 / scale,
        ];
        Some(Pose { center, scale })
    }

    /// Shows all of `area` at once.
    pub fn jump(&mut self, area: Rect, insets: Insets) {
        self.jump_near(area, insets, CLOSEST);
    }

    /// The same, no closer than `closest` pixels per nanometre.
    pub fn jump_near(&mut self, area: Rect, insets: Insets, closest: f64) {
        if let Some(pose) = self.pose_for(area, insets, closest) {
            self.pose = pose;
            self.motion = Motion::Still;
        }
    }

    /// Where this looks, or will once it has come to rest.
    pub fn pose(&self) -> Pose {
        match self.motion {
            Motion::Flight { to, .. } => to,
            _ => self.pose,
        }
    }

    pub fn set(&mut self, pose: Pose) {
        self.pose = pose;
        self.motion = Motion::Still;
    }

    /// Looks at a point from the front or the back, with this many pixels per nanometre.
    pub fn look(&mut self, center: Point, scale: f64, flipped: bool) {
        self.set(Pose { center, scale: scale.clamp(FARTHEST, CLOSEST) });
        self.flipped = flipped;
    }

    /// Glides until all of `area` is seen, no closer than `closest` pixels per nanometre.
    pub fn fly(&mut self, area: Rect, insets: Insets, closest: f64) {
        if let Some(to) = self.pose_for(area, insets, closest) {
            self.motion = Motion::Flight { from: self.pose, to, time: 0.0 };
        }
    }

    /// Moves on by `dt` seconds.
    pub fn advance(&mut self, dt: f64) {
        match self.motion {
            Motion::Still => {}
            Motion::Zoom { screen, board, scale } => {
                let left = (scale / self.pose.scale).ln();
                if left.abs() < 1e-3 {
                    self.pose.scale = scale;
                    self.motion = Motion::Still;
                } else {
                    self.pose.scale *= (left * (1.0 - (-dt * ZOOM_RATE).exp())).exp();
                }
                self.hold(board, screen);
            }
            Motion::Flight { from, to, time } => {
                let time = time + dt / FLIGHT;
                if time >= 1.0 {
                    self.pose = to;
                    self.motion = Motion::Still;
                } else {
                    self.pose = between(from, to, 1.0 - (1.0 - time).powi(3));
                    self.motion = Motion::Flight { from, to, time };
                }
            }
        }
    }

    pub fn view(&self) -> View {
        View {
            center: ecad_geom::pt(round(self.pose.center[0]), round(self.pose.center[1])),
            scale: self.pose.scale,
            flipped: self.flipped,
            width: self.size[0] as u32,
            height: self.size[1] as u32,
            thinnest: 0.0,
        }
    }
}

/// A pose on the way, chosen so that the path looks like one straight zoom.
fn between(from: Pose, to: Pose, t: f64) -> Pose {
    let (wide, goal) = (1.0 / from.scale, 1.0 / to.scale);
    let width = wide * (goal / wide).powf(t);
    let left =
        if (wide / goal - 1.0).abs() < 1e-3 { 1.0 - t } else { (width - goal) / (wide - goal) };
    let mix = |i: usize| to.center[i] + (from.center[i] - to.center[i]) * left;
    Pose { center: [mix(0), mix(1)], scale: 1.0 / width }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::pt;

    fn near(a: Point, b: Point, by: f64) -> bool {
        (a[0] - b[0]).abs() < by && (a[1] - b[1]).abs() < by
    }

    fn settle(c: &mut Camera) {
        for _ in 0..600 {
            c.advance(1.0 / 120.0);
        }
        assert!(!c.moving());
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        for flip in [false, true] {
            let mut c = Camera::new([1200.0, 800.0]);
            if flip {
                c.flip();
            }
            let at = [913.0, 77.0];
            let before = c.to_board(at);
            c.zoom(7.0, at);
            for _ in 0..5 {
                c.advance(1.0 / 60.0);
                assert!(near(c.to_board(at), before, 1.0));
            }
            settle(&mut c);
            assert!(near(c.to_board(at), before, 1.0));
            assert!((c.scale() / 7e-5 - 1.0).abs() < 1e-9);
        }
    }

    #[test]
    fn pan_during_a_zoom_moves_with_the_pointer() {
        let mut c = Camera::new([1000.0, 1000.0]);
        let under = c.to_board([400.0, 300.0]);
        c.zoom(3.0, [400.0, 300.0]);
        c.advance(0.01);
        c.pan([50.0, -20.0]);
        settle(&mut c);
        assert!(near(c.to_board([450.0, 280.0]), under, 1.0));
    }

    #[test]
    fn a_flight_ends_with_the_area_in_the_free_room() {
        let mut c = Camera::new([1600.0, 900.0]);
        c.flip();
        let area = Rect::of([pt(10_000_000, 20_000_000), pt(90_000_000, 70_000_000)]);
        c.fly(area, [0.0, 50.0, 300.0, 0.0], 1.0);
        settle(&mut c);
        for p in [area.min, area.max] {
            let s = c.to_screen([p.x as f64, p.y as f64]);
            assert!(s[0] > 0.0 && s[0] < 1300.0 && s[1] > 50.0 && s[1] < 900.0, "{s:?}");
        }
    }

    #[test]
    fn screen_and_board_agree() {
        let mut c = Camera::new([1600.0, 900.0]);
        c.flip();
        c.pan([33.0, 12.0]);
        let p = [123.0, 456.0];
        assert!(near(c.to_screen(c.to_board(p)), p, 1e-6));
    }
}
