//! Pointing with the arrow keys. A cross goes from one place of the grid to the next, or from pin
//! to pin, and Enter does there what a click does.

use crate::app::App;
use crate::camera::Point;
use crate::change::nearest;
use crate::input::{Button, Key, Mods};
use crate::spots;
use crate::theme;
use crate::ui::Area;
use ecad_geom::{Pt, pt};

/// How far the cross stays from the edges of what is seen, in points.
const MARGIN: f64 = 48.0;
/// Steps of the grid with Shift.
const FAR: i32 = 10;

/// Where the arrow keys lead to on screen, or `None` if this is not one of them.
fn way_of(key: Key) -> Option<[i32; 2]> {
    Some(match key {
        Key::Left => [-1, 0],
        Key::Right => [1, 0],
        Key::Up => [0, -1],
        Key::Down => [0, 1],
        _ => return None,
    })
}

impl App {
    /// Moves the cross, or what is selected. Gives `false` for all other keys.
    pub(crate) fn point_key(&mut self, key: Key, mods: Mods) -> bool {
        if self.doc.is_none() || self.in_space() || self.in_window() || mods.alt {
            return false;
        }
        let Some([x, y]) = way_of(key) else { return false };
        let side = if self.camera.flipped() { -1 } else { 1 };
        let way = pt(x * side, y);
        let step = self.snap_step() * if mods.shift { FAR as f64 } else { 1.0 };
        let by = |way: Pt| pt((way.x as f64 * step) as i32, (way.y as f64 * step) as i32);
        let is_idle = self.moving.is_none() && self.drawing.is_none();
        if is_idle && self.has_selection() && !mods.command {
            self.nudge(by(way));
            return true;
        }
        let from = self.hand.unwrap_or_else(|| self.first_place());
        let to = if mods.command {
            let Some(to) = self.next_stop(from, way) else { return true };
            to
        } else {
            let step = self.snap_step();
            let on = |v: i32, way: i32| if way == 0 { v } else { nearest(v as f64, step) };
            pt(on(from.x, way.x), on(from.y, way.y)) + by(way)
        };
        self.point_at(to);
        true
    }

    /// Whether a place on screen shows the design, and not a panel.
    pub(crate) fn is_on_design(&self, p: Point) -> bool {
        let [left, top, right, bottom] = self.insets();
        let [w, h] = self.camera.size();
        (left..w - right).contains(&p[0]) && (top..h - bottom).contains(&p[1])
    }

    /// Where the cross begins: at the pointer, at what is moved, or in the middle.
    pub(crate) fn first_place(&self) -> Pt {
        if let Some(at) = self.moving.as_ref().map(|m| m.held_at()) {
            return at;
        }
        let [left, top, right, bottom] = self.insets();
        let [w, h] = self.camera.size();
        let middle = [(left + w - right) / 2.0, (top + h - bottom) / 2.0];
        let at = self.board_point(self.pointer.filter(|p| self.is_on_design(*p)).unwrap_or(middle));
        let step = self.snap_step();
        pt(nearest(at.x as f64, step), nearest(at.y as f64, step))
    }

    /// Takes the cross to a place, and shows it if it is out of sight.
    pub(crate) fn point_at(&mut self, at: Pt) {
        self.hand = Some(at);
        let margin = MARGIN * self.ui.scale as f64;
        let [left, top, right, bottom] = self.insets();
        let [w, h] = self.camera.size();
        let p = self.camera.to_screen([at.x as f64, at.y as f64]);
        let pull = |v: f64, from: f64, to: f64| {
            if to <= from { 0.0 } else { v.clamp(from, to) - v }
        };
        let by = [
            pull(p[0], left + margin, w - right - margin),
            pull(p[1], top + margin, h - bottom - margin),
        ];
        if by != [0.0; 2] {
            self.camera.pan(by);
        }
        self.keep_hand();
    }

    /// Something was taken by key and wants to be seen, wherever the mouse is.
    pub(crate) fn show_in_hand(&mut self) {
        if !self.pointer.is_some_and(|p| self.is_on_design(p)) {
            self.point_at(self.first_place());
        }
    }

    /// The cross stays where it is on the board when the view changes.
    pub(crate) fn keep_hand(&mut self) {
        let Some(at) = self.hand else { return };
        let p = self.camera.to_screen([at.x as f64, at.y as f64]);
        let k = self.ui.scale;
        self.pointer = Some(p);
        self.ui.input.pointer = Some([p[0] as f32 / k, p[1] as f32 / k]);
    }

    /// The mouse has the word again.
    pub(crate) fn drop_hand(&mut self) {
        self.hand = None;
    }

    /// Whether Enter is a click at the cross.
    pub(crate) fn hand_clicks(&self) -> bool {
        self.hand.is_some()
            && !self.in_window()
            && !self.takes_text()
            && self.ui.focus().is_none()
            && (self.moving.is_some() || self.drawing.is_some() || !self.has_selection())
    }

    /// A click there. Twice at the same place is a double click, however long it takes.
    pub(crate) fn click_at_hand(&mut self) {
        self.keep_hand();
        let steady = 2.0 * self.ui.scale as f64;
        if let (Some(p), Some((when, q))) = (self.pointer, &mut self.last_click)
            && (p[0] - q[0]).hypot(p[1] - q[1]) < steady
        {
            *when = self.now;
        }
        for (down, up) in [(Some(Button::Left), None), (None, Some(Button::Left))] {
            (self.ui.input.pressed, self.ui.input.released) = (down, up);
            self.pass(0.0);
        }
    }

    /// The next pin, pad or end in a direction.
    fn next_stop(&self, from: Pt, way: Pt) -> Option<Pt> {
        let doc = self.doc.as_ref()?;
        let stops: Vec<Pt> = match &doc.pages {
            Some(pages) => spots::ends(pages).iter().map(|s| s.at).collect(),
            None => {
                let board = &doc.board;
                let pads = board.footprints.iter().flat_map(|f| &f.pads).map(|p| p.position);
                pads.chain(board.vias.iter().map(|v| v.position)).collect()
            }
        };
        let far = |to: &Pt| {
            let (dx, dy) = (to.x as i64 - from.x as i64, to.y as i64 - from.y as i64);
            let (wx, wy) = (way.x as i64, way.y as i64);
            let (along, across) = (dx * wx + dy * wy, (dx * wy - dy * wx).abs());
            (along > 0 && across <= 2 * along).then_some(along + 3 * across)
        };
        let all = stops.into_iter().filter_map(|p| Some((far(&p)?, p)));
        all.min_by_key(|(far, p)| (*far, p.x, p.y)).map(|(_, p)| p)
    }

    /// The cross itself.
    pub(crate) fn draw_hand(&mut self) {
        let Some(at) = self.hand else { return };
        let k = self.ui.scale as f64;
        let [x, y] = self.camera.to_screen([at.x as f64, at.y as f64]).map(|v| (v / k) as f32);
        // White on a dark rim, to be seen on copper of any colour.
        for (rim, color) in [(1.0, theme::GROUND), (0.0, theme::TEXT)] {
            for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0f32)] {
                let (near, far) = (5.0, 17.0);
                let from = [x + dx * near, y + dy * near];
                let to = [x + dx * far, y + dy * far];
                let half = 0.75 + rim;
                let (l, t) = (from[0].min(to[0]) - half, from[1].min(to[1]) - half);
                let (w, h) = ((from[0] - to[0]).abs(), (from[1] - to[1]).abs());
                self.ui.fill(Area::new(l, t, w + 2.0 * half, h + 2.0 * half), 0.0, color);
            }
        }
    }
}
