//! The board in 3D: its own camera, what the pointer does there, and the panel beside it.

use crate::app::{App, Command, Drag};
use crate::camera::Point;
use crate::document::Target;
use crate::gpu::Stage;
use crate::input::{Button, Cursor};
use crate::theme::{self, Color};
use crate::ui::{Area, Side, id, text};
use ecad_board::Layer;
use ecad_geom::{Rect, pt, round};
use ecad_library::Places;
use ecad_render3d::glam::{Vec2, Vec3, vec2, vec3};
use ecad_render3d::{Camera, Hit, Picker, Renderer, Show};
use ecad_space::{Finder, Look, Shelf, Source, Space, usual_masks};
use std::path::PathBuf;
use wgpu::ErrorFilter;

/// How far the view is turned and tilted when it opens.
const ANGLE: [f32; 2] = [0.42, 0.85];
const FLIGHT: f32 = 0.45;
/// How fast a zoom step settles, per second, as on the flat board.
const ZOOM_RATE: f32 = 28.0;
/// Seconds without a movement after which the picture gets finer.
const REST: f64 = 0.12;
const MASK: &str = "Solder mask";
/// The room for one colour to pick.
const DOT: f32 = 22.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Motion {
    Still,
    /// What is left of a zoom, as a logarithm, and the pixel that it goes to.
    Zoom {
        left: f32,
        at: Vec2,
    },
    Flight {
        from: Camera,
        to: Camera,
        time: f32,
    },
}

/// The view in 3D. It stays as it is while the flat board or the schematic is shown.
pub struct InSpace {
    is_on: bool,
    /// On the way back to the flat board.
    leaving: bool,
    pub camera: Camera,
    motion: Motion,
    pub show: Show,
    /// Where models are kept for the next time.
    pub folder: Option<PathBuf>,
    space: Option<Space>,
    finder: Option<Finder>,
    shelf: Option<Shelf>,
    /// The board has changed since `space` was made.
    stale: bool,
    /// The camera has not seen this board yet.
    is_new: bool,
    board_is_new: bool,
    parts_are_new: bool,
    renderer: Option<Renderer>,
    /// When something moved last.
    touched: f64,
    /// Whether the picture is to become finer after a rest.
    waits: bool,
    /// What the pointer met, and from where it was asked.
    met: Option<(Point, Camera, Option<Hit>)>,
}

impl Default for InSpace {
    fn default() -> InSpace {
        let [r, g, b, _] = theme::TEXT.0;
        InSpace {
            is_on: false,
            leaving: false,
            camera: Camera::default(),
            motion: Motion::Still,
            show: Show {
                accent: [r, g, b],
                // The same greys as around it: the ground, a little lighter behind the board.
                background: [[0.172, 0.172, 0.165], [0.071, 0.071, 0.067]],
                ..Show::default()
            },
            folder: None,
            space: None,
            finder: None,
            shelf: None,
            stale: true,
            is_new: true,
            board_is_new: false,
            parts_are_new: false,
            renderer: None,
            touched: 0.0,
            waits: false,
            met: None,
        }
    }
}

impl InSpace {
    /// Another board was opened, or files may have changed.
    pub(crate) fn forget(&mut self, is_other: bool) {
        self.finder = None;
        self.stale = true;
        self.is_new |= is_other;
    }

    pub(crate) fn change(&mut self) {
        self.stale = true;
    }

    fn picker(&self) -> Option<Picker<'_>> {
        Some(Picker { space: self.space.as_ref()?, shelf: self.shelf.as_ref()? })
    }

    fn fly(&mut self, to: Camera) {
        self.motion = Motion::Flight { from: self.camera, to, time: 0.0 };
    }

    /// Where the camera is, or will be once it has come to rest.
    fn goal(&self) -> Camera {
        if let Motion::Flight { to, .. } = self.motion { to } else { self.camera }
    }

    /// The same, with its target on the face of the board that it sees.
    fn landed(&self) -> Camera {
        let mut out = self.goal();
        let half = self.space.as_ref().map_or(0.0, |s| s.body.thickness / 2.0);
        out.land(if out.is_behind() { -half } else { half });
        out
    }

    pub(crate) fn is_moving(&self) -> bool {
        self.motion != Motion::Still
    }

    /// Models that are still being read.
    pub fn waiting(&self) -> usize {
        self.shelf.as_ref().map_or(0, Shelf::waiting)
    }

    /// Footprints of which no model could be found or read. Most have an estimated body.
    fn without_model(&self) -> Vec<u32> {
        let (Some(space), Some(shelf)) = (&self.space, &self.shelf) else { return Vec::new() };
        let mut out: Vec<u32> = Vec::new();
        let mut found: Vec<u32> = Vec::new();
        for p in &space.parts {
            let is_missing = p.source.as_ref().is_none_or(|s| {
                matches!(s, Source::Made(..)) || matches!(shelf.get(s), Some(None))
            });
            let list = if is_missing { &mut out } else { &mut found };
            if list.last() != Some(&p.footprint) {
                list.push(p.footprint);
            }
        }
        // Both are in the order of the footprints.
        out.retain(|f| found.binary_search(f).is_err());
        out
    }

    /// For a rectangle of the window, `room`, inside of the whole.
    fn fitted(&self, camera: Camera, [min, max]: [Vec3; 2], size: Vec2, room: [Vec2; 2]) -> Camera {
        let mut out = camera;
        let inner = room[1] - room[0];
        out.fit(min, max, inner);
        out.distance *= size.y / inner.y;
        // To the middle of the free room.
        let aside = (room[0] + room[1] - size) / 2.0;
        out.pan(aside, size);
        out
    }
}

fn angled(is_behind: bool) -> Camera {
    let camera = Camera { turn: ANGLE[0], tilt: ANGLE[1], ..Camera::default() };
    if is_behind { camera.flipped() } else { camera }
}

fn straight(is_behind: bool) -> Camera {
    if is_behind { Camera::default().flipped() } else { Camera::default() }
}

impl App {
    /// Whether the board is seen in 3D.
    pub fn in_space(&self) -> bool {
        self.depth.is_on && self.doc.as_ref().is_some_and(|d| !d.is_schematic())
    }

    fn window_size(&self) -> Vec2 {
        let [w, h] = self.camera.size();
        vec2(w as f32, h as f32)
    }

    /// The part of the window without panels, in pixels.
    fn free_room(&self) -> [Vec2; 2] {
        let [left, top, right, bottom] = self.insets().map(|v| v as f32);
        let size = self.window_size();
        let inner = vec2(size.x - left - right, size.y - top - bottom).max(size * 0.2);
        [vec2(left, top), vec2(left, top) + inner]
    }

    /// All of the board, seen from the direction of `camera`.
    fn whole(&self, camera: Camera) -> Camera {
        let Some(picker) = self.depth.picker() else { return camera };
        self.depth.fitted(camera, picker.bounds(), self.window_size(), self.free_room())
    }

    /// Goes from the flat board or the schematic to the board in 3D, or back.
    pub(crate) fn enter_or_leave_space(&mut self) {
        if self.in_space() && !self.depth.leaving {
            let flat = self.flat_view();
            self.depth.leaving = true;
            return self.depth.fly(flat);
        }
        if self.on_schematic() {
            if let Some(loading) = &mut self.loading_other {
                loading.then = Some(Command::Space);
                return;
            }
            self.switch();
            if self.on_schematic() {
                return;
            }
        }
        self.depth.leaving = false;
        if self.in_space() {
            // Only turned back halfway, or shown again after the schematic.
            return;
        }
        self.depth.is_on = true;
        self.hover(None);
        self.refresh_space();
        let is_behind = self.camera.flipped();
        let start = self.like_flat();
        self.depth.camera = start;
        let whole = self.whole(angled(is_behind));
        // Who looks at a detail goes on looking at it.
        let is_near = start.distance < 0.5 * whole.distance;
        let near = Camera { target: start.target, distance: start.distance, ..whole };
        self.depth.fly(if is_near { near } else { whole });
    }

    /// Goes back to the flat board at once.
    pub(crate) fn leave_space(&mut self) {
        if !self.in_space() {
            return;
        }
        let flat = self.flat_view();
        self.depth.camera = flat;
        self.depth.motion = Motion::Still;
        (self.depth.is_on, self.depth.leaving, self.drag) = (false, false, None);
        let Some(space) = &self.depth.space else { return };
        let (x, y) = (space.origin.x as f64, space.origin.y as f64);
        let center = [x + flat.target.x as f64 * 1e6, y - flat.target.y as f64 * 1e6];
        let scale = 1e-6 / flat.pixel_at_target(self.window_size()) as f64;
        self.camera.look(center, scale, flat.is_behind());
    }

    /// Where the camera stands to show just what the flat board shows.
    fn like_flat(&self) -> Camera {
        let is_behind = self.camera.flipped();
        let mut out = straight(is_behind);
        let Some(space) = &self.depth.space else { return out };
        let [w, h] = self.camera.size();
        let [x, y] = self.camera.to_board([w / 2.0, h / 2.0]);
        let [x, y] = space.at(pt(round(x), round(y)));
        let half = space.body.thickness / 2.0;
        out.target = vec3(x, y, if is_behind { -half } else { half });
        out.distance = 1e-6
            / self.camera.scale() as f32
            / Camera { distance: 1.0, ..out }.pixel_at_target(self.window_size());
        out
    }

    /// Straight above or below what is seen now.
    fn flat_view(&self) -> Camera {
        let now = self.depth.landed();
        Camera { target: now.target, distance: now.distance, ..straight(now.is_behind()) }
    }

    /// Looks at the front, at the back, or at an angle.
    pub(crate) fn look_from(&mut self, command: Command) {
        let is_behind = self.depth.goal().is_behind();
        let to = match command {
            Command::Front => straight(false),
            Command::Back => straight(true),
            _ => angled(is_behind),
        };
        self.depth.fly(self.whole(to));
    }

    pub(crate) fn fit_space(&mut self) {
        self.depth.fly(self.whole(self.depth.goal()));
    }

    pub(crate) fn flip_space(&mut self) {
        self.depth.fly(self.depth.landed().flipped());
    }

    /// Goes to what is selected, on the side where it is.
    pub(crate) fn look_at_selection(&mut self) {
        let (Some(doc), Some(space)) = (&self.doc, &self.depth.space) else { return };
        let Some(picker) = self.depth.picker() else { return };
        let half = space.body.thickness / 2.0;
        let mut ends = [Vec3::INFINITY, Vec3::NEG_INFINITY];
        for t in &doc.selection {
            let part = if let Target::Part(f) = *t { picker.part(f) } else { None };
            let [min, max] = part.unwrap_or_else(|| {
                let area = doc.bounds_of(&[*t]);
                let (a, b) = (space.at(area.min), space.at(area.max));
                [vec3(a[0], b[1], -half), vec3(b[0], a[1], half)]
            });
            if min.cmple(max).all() {
                ends = [ends[0].min(min), ends[1].max(max)];
            }
        }
        if ends[0].x > ends[1].x {
            return;
        }
        // Room around it, so that one sees where it is.
        let margin = ((ends[1] - ends[0]).max_element() * 0.35).clamp(1.0, 20.0);
        let margin = vec3(margin, margin, 0.0);
        let ends = [ends[0] - margin, ends[1] + margin];
        let mut camera = self.depth.goal();
        let side = |t: &Target| match t {
            Target::Part(f) => doc.board.footprints.get(*f as usize).map(|f| f.side == Layer::B_CU),
            _ => None,
        };
        let sides: Vec<bool> = doc.selection.iter().filter_map(side).collect();
        if !sides.is_empty() && sides.iter().all(|s| *s != camera.is_behind()) {
            camera = camera.flipped();
        }
        let to = self.depth.fitted(camera, ends, self.window_size(), self.free_room());
        self.depth.fly(to);
    }

    /// Whether the middle of this is in the free part of the picture, seen from its side.
    pub(crate) fn sees_in_space(&self, area: Rect) -> bool {
        let Some(space) = &self.depth.space else { return false };
        let (a, b) = (space.at(area.min), space.at(area.max));
        let size = self.window_size();
        let middle = vec3((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0, 0.0);
        let at = self.depth.goal().clip(size, Vec2::ZERO).project_point3(middle);
        let at = vec2((at.x + 1.0) / 2.0 * size.x, (1.0 - at.y) / 2.0 * size.y);
        let [low, high] = self.free_room();
        at.cmpge(low).all() && at.cmple(high).all()
    }

    pub(crate) fn zoom_space(&mut self, by: f64, at: Point) {
        let by = -(by as f32);
        let left = if let Motion::Zoom { left, .. } = self.depth.motion { left } else { 0.0 };
        self.depth.leaving = false;
        self.depth.motion = Motion::Zoom { left: left + by, at: vec2(at[0] as f32, at[1] as f32) };
    }

    /// Two fingers turn the board, and move it with Shift.
    pub(crate) fn scroll_space(&mut self, by: Point) {
        let by = vec2(by[0] as f32, by[1] as f32);
        self.hold_space();
        if self.ui.input.mods.shift {
            self.depth.camera.pan(by, self.window_size());
        } else {
            self.depth.camera.orbit(by / self.ui.scale);
        }
    }

    /// The pointer takes over from whatever moves.
    fn hold_space(&mut self) {
        self.depth.motion = Motion::Still;
        self.depth.leaving = false;
        self.depth.camera = self.depth.landed();
        self.depth.touched = self.now;
    }

    /// Takes in changes of the board and models that have been read, and moves the camera on.
    pub(crate) fn advance_space(&mut self, dt: f32) {
        if self.changed.board {
            self.depth.change();
        }
        if !self.in_space() {
            return;
        }
        self.refresh_space();
        let size = self.window_size();
        let s = &mut self.depth;
        match s.motion {
            Motion::Still => {}
            Motion::Zoom { left, at } => {
                let step =
                    if left.abs() < 1e-3 { left } else { left * (1.0 - (-dt * ZOOM_RATE).exp()) };
                s.camera.zoom(step.exp(), at, size);
                let left = left - step;
                s.motion = if left == 0.0 { Motion::Still } else { Motion::Zoom { left, at } };
            }
            Motion::Flight { from, to, time } => {
                let time = time + dt / FLIGHT;
                if time < 1.0 {
                    s.camera = from.towards(&to, 1.0 - (1.0 - time).powi(3));
                    s.motion = Motion::Flight { from, to, time };
                } else {
                    s.camera = to;
                    s.motion = Motion::Still;
                }
            }
        }
        if s.is_moving() {
            s.touched = self.now;
        } else if s.leaving {
            return self.leave_space();
        }
        // Commands ask the flat view which side is seen.
        if self.depth.camera.is_behind() != self.camera.flipped() {
            self.camera.flip();
        }
    }

    fn refresh_space(&mut self) {
        let Some(doc) = self.doc.as_ref().filter(|d| !d.is_schematic()) else { return };
        let s = &mut self.depth;
        if s.shelf.is_none() {
            let wake = self.wake.clone();
            s.shelf = Some(Shelf::new(s.folder.clone(), self.compute.clone(), move || wake()));
        }
        let Some(shelf) = &mut s.shelf else { return };
        shelf.compute = self.compute.clone();
        if std::mem::take(&mut s.stale) || s.space.is_none() {
            let finder = s.finder.get_or_insert_with(|| {
                let folder = doc.path.parent().map(PathBuf::from).unwrap_or_default();
                Finder::new(Places::of_user(&folder))
            });
            let new = Space::new(&doc.board, finder);
            shelf.fetch(&doc.board, &new);
            if let Some(old) = &s.space {
                // The middle of the board may be somewhere else now.
                let [x, y] = new.at(old.origin);
                s.camera.target += vec3(x, y, 0.0);
            }
            s.space = Some(new);
            (s.board_is_new, s.parts_are_new, s.met) = (true, true, None);
        }
        if shelf.update() {
            (s.parts_are_new, s.met) = (true, None);
        }
        if std::mem::take(&mut s.is_new) {
            let whole = self.whole(angled(false));
            (self.depth.camera, self.depth.motion) = (whole, Motion::Still);
        }
    }

    fn meets(&mut self, p: Point) -> Option<Hit> {
        let camera = self.depth.camera;
        if let Some((_, _, hit)) = self.depth.met.filter(|m| (m.0, m.1) == (p, camera)) {
            return hit;
        }
        let ray = camera.ray(vec2(p[0] as f32, p[1] as f32), self.window_size());
        let show = self.depth.show;
        let hit = self.depth.picker()?.hit(&ray, show.parts, show.left_out);
        self.depth.met = Some((p, camera, hit));
        hit
    }

    /// The point of the board under the pointer, in nanometres.
    pub(crate) fn under_pointer(&mut self) -> Option<Point> {
        let hit = self.meets(self.pointer?)?;
        let origin = self.depth.space.as_ref()?.origin;
        let (Hit::Part { at, .. } | Hit::Board { at, .. }) = hit;
        Some([origin.x as f64 + at.x as f64 * 1e6, origin.y as f64 - at.y as f64 * 1e6])
    }

    fn part_at(&mut self, p: Point) -> Option<Target> {
        let hit = self.meets(p)?;
        let doc = self.doc.as_ref()?;
        match hit {
            Hit::Part { footprint, .. } => Some(Target::Part(footprint)),
            // Without its model a part is where it is on the flat board.
            Hit::Board { is_back, .. } => {
                let [x, y] = self.under_pointer_at(hit)?;
                let found = doc.pick(pt(round(x), round(y)), 0.0, is_back);
                found.into_iter().find(|t| matches!(t, Target::Part(_)))
            }
        }
        .filter(|t| matches!(t, Target::Part(f) if (*f as usize) < doc.board.footprints.len()))
    }

    fn under_pointer_at(&self, hit: Hit) -> Option<Point> {
        let origin = self.depth.space.as_ref()?.origin;
        let (Hit::Part { at, .. } | Hit::Board { at, .. }) = hit;
        Some([origin.x as f64 + at.x as f64 * 1e6, origin.y as f64 - at.y as f64 * 1e6])
    }

    /// The pointer over the board in 3D.
    pub(crate) fn space_canvas(&mut self, steady: f64) {
        let input = &self.ui.input;
        let (pressed, released, mods) = (input.pressed, input.released, input.mods);
        let free = !self.over_ui() && !self.ui.is_held();
        let Some(p) = self.pointer else {
            if self.drag.is_none() {
                self.hover(None);
            }
            return;
        };
        match pressed.filter(|_| free) {
            Some(Button::Middle | Button::Right) => self.drag = Some(Drag::Pan { last: p }),
            Some(Button::Left) if self.space => self.drag = Some(Drag::Pan { last: p }),
            Some(Button::Left) => self.drag = Some(Drag::Press { start: p }),
            None => {}
        }
        if let Some(Drag::Press { start }) = self.drag
            && (p[0] - start[0]).hypot(p[1] - start[1]) > steady
        {
            let pans = mods.shift;
            self.drag =
                Some(if pans { Drag::Pan { last: start } } else { Drag::Orbit { last: start } });
        }
        if let Some(Drag::Pan { last } | Drag::Orbit { last }) = self.drag
            && p != last
        {
            let by = vec2((p[0] - last[0]) as f32, (p[1] - last[1]) as f32);
            self.hold_space();
            if matches!(self.drag, Some(Drag::Pan { .. })) {
                self.depth.camera.pan(by, self.window_size());
                self.drag = Some(Drag::Pan { last: p });
            } else {
                self.depth.camera.orbit(by / self.ui.scale);
                self.drag = Some(Drag::Orbit { last: p });
            }
        }
        if released.is_some()
            && let Some(Drag::Press { start }) = self.drag.take()
        {
            self.click_in_space(start, steady);
        }
        self.ui.cursor = match self.drag {
            Some(Drag::Pan { .. } | Drag::Orbit { .. }) => Cursor::Grabbing,
            None if free && self.space => Cursor::Hand,
            _ => self.ui.cursor,
        };
        if self.drag.is_some() || self.depth.is_moving() {
            self.hover(None);
        } else if free {
            let part = self.part_at(p);
            self.hover(part);
        }
    }

    fn click_in_space(&mut self, p: Point, steady: f64) {
        let found = self.part_at(p);
        let before = self.last_click.replace((self.now, p));
        let is_double = before.is_some_and(|(t, q)| {
            self.now - t < crate::app::DOUBLE_CLICK && (p[0] - q[0]).hypot(p[1] - q[1]) <= steady
        });
        let mut chosen = self.doc.as_ref().map_or(Vec::new(), |d| d.selection.clone());
        match (found, self.ui.input.mods.shift) {
            (Some(t), true) => match chosen.iter().position(|c| *c == t) {
                Some(i) => drop(chosen.remove(i)),
                None => chosen.push(t),
            },
            (None, true) => return,
            (found, false) => chosen = found.into_iter().collect(),
        }
        self.select(chosen);
        if is_double && found.is_some() {
            self.look_at_selection();
        }
    }

    /// Draws the picture, if the board is seen in 3D. Also tells whether to go on at once.
    pub(crate) fn draw_space(&mut self, stage: &Stage) -> Option<(wgpu::TextureView, bool)> {
        if !self.in_space() {
            return None;
        }
        // What the graphics card cannot do must not end the program, with work that is not saved.
        let kinds = [ErrorFilter::Validation, ErrorFilter::Internal, ErrorFilter::OutOfMemory];
        let scopes = kinds.map(|k| stage.device().push_error_scope(k));
        let out = self.picture_of_space(stage);
        // The last one that was opened has to be closed first.
        let errors = scopes.into_iter().rev().filter_map(|s| pollster::block_on(s.pop()));
        let Some(error) = errors.reduce(|first, _| first) else { return out };
        eprintln!("3D view: {error}");
        self.leave_space();
        self.depth.renderer = None;
        (self.depth.board_is_new, self.depth.parts_are_new) = (true, true);
        self.tell("The graphics card cannot show this board in 3D".to_owned(), true);
        None
    }

    fn picture_of_space(&mut self, stage: &Stage) -> Option<(wgpu::TextureView, bool)> {
        let doc = self.doc.as_ref()?;
        let s = &mut self.depth;
        let (space, shelf) = (s.space.as_ref()?, s.shelf.as_ref()?);
        let renderer = s
            .renderer
            .get_or_insert_with(|| Renderer::new(stage.device().clone(), stage.queue().clone()));
        if std::mem::take(&mut s.board_is_new) {
            renderer.set_board(&doc.scene, space);
        }
        if std::mem::take(&mut s.parts_are_new) {
            renderer.set_parts(space, shelf);
        }
        let part = |t: &Target| if let Target::Part(f) = t { Some(*f) } else { None };
        let chosen: Vec<u32> = doc.selection.iter().filter_map(part).collect();
        renderer.choose(&doc.scene, space, &chosen, doc.hover.as_ref().and_then(part));
        let rests = self.now - s.touched >= REST;
        let show = Show { refine: rests, ..s.show };
        let [w, h] = self.camera.size().map(|v| v as u32);
        let mut encoder = stage.device().create_command_encoder(&Default::default());
        let more = renderer.draw(&mut encoder, &s.camera, (w, h), &show);
        stage.queue().submit([encoder.finish()]);
        s.waits = !rests;
        Some((renderer.picture()?.clone(), more || s.is_moving()))
    }

    /// When the picture starts to get finer, in seconds from now.
    pub(crate) fn time_to_refine(&self) -> Option<f64> {
        let s = &self.depth;
        (self.in_space() && s.waits).then(|| (REST - (self.now - s.touched)).max(0.0))
    }

    pub(crate) fn space_panel_height(&self) -> f32 {
        let has_note = self.depth.waiting() > 0 || !self.depth.without_model().is_empty();
        38.0 + 30.0 + 8.0 + 8.0 * theme::ROW + if has_note { 42.0 } else { 8.0 }
    }

    /// Has the board made with a solder mask of this colour.
    pub fn paint_mask(&mut self, color: &str) {
        if self.refuses() {
            return;
        }
        let Some(doc) = self.doc.as_mut().filter(|d| !d.is_schematic()) else { return };
        let label = "Colour of the solder mask";
        if let Err(e) = doc.change(label, |e| e.set_mask_color(color).map(|()| None)) {
            return self.tell(format!("{label} did not work: {e}"), true);
        }
        self.after_change();
    }

    /// What is shown of the board in 3D, in place of the layers.
    pub(crate) fn space_panel(&mut self, area: Area) {
        let mut rest = area;
        let head = rest.cut_top(38.0).inset(theme::PADDING, 0.0);
        self.ui.text(head, Side::Left, "View in 3D", text(theme::BODY, theme::TEXT).semibold());
        let mut tabs = rest.cut_top(30.0).inset(theme::PADDING - 2.0, 1.0);
        let width = tabs.w / 3.0;
        for (command, label) in
            [(Command::Front, "Front"), (Command::Back, "Back"), (Command::Default, "Angled")]
        {
            let place = tabs.cut_left(width).inset(2.0, 0.0);
            if self.ui.button(label, place, label, false) {
                self.run(command);
            }
        }
        rest.cut_top(8.0);
        let look = self.doc.as_ref().map(|d| Look::new(&d.board));
        let painted =
            look.filter(|l| l.has_mask != [false; 2]).map(|l| l.mask[usize::from(!l.has_mask[0])]);
        let mut paint = None;
        let mut show = self.depth.show;
        let rows = [
            ("Parts", &mut show.parts),
            ("Parts that are not fitted", &mut show.left_out),
            ("Boxes for missing models", &mut show.rooms),
            ("Copper", &mut show.copper),
            (MASK, &mut show.mask),
            ("Silkscreen", &mut show.silk),
            ("Solder paste", &mut show.paste),
        ];
        let ui = &mut self.ui;
        ui.scrolled("space", rest, |ui, at| {
            let mut left = at;
            for (label, on) in rows {
                let row = left.cut_top(theme::ROW).inset(theme::PADDING, 0.0);
                if ui.check(label, row, label, *on) {
                    *on = !*on;
                }
                if let (MASK, Some(now)) = (label, painted) {
                    let mut dots = left.cut_top(theme::ROW).inset(theme::PADDING, 0.0);
                    dots.cut_left(26.0 - DOT / 2.0 + 4.0);
                    let named = usual_masks().find(|m| m.1 == now).map_or("Own colour", |m| m.0);
                    let mut name = (named, theme::QUIET);
                    for (color, look) in usual_masks() {
                        let place = dots.cut_left(DOT);
                        let r = ui.sense(id(("mask", color)), place);
                        if r.hovered {
                            name = (color, theme::TEXT);
                        }
                        let [red, green, blue, _] = look;
                        let size = if look == now { 14.0 } else { 12.0 };
                        let dot = place.inset((place.w - size) / 2.0, (place.h - size) / 2.0);
                        if look == now || r.hovered {
                            let ring = dot.inset(-3.0, -3.0);
                            let edge = if look == now { theme::TEXT } else { theme::CONTROL };
                            ui.frame(ring, ring.w / 2.0, Color::CLEAR, edge);
                        }
                        ui.frame(dot, size / 2.0, Color([red, green, blue, 1.0]), theme::CONTROL);
                        if r.clicked && look != now {
                            paint = Some(color);
                        }
                    }
                    ui.text(row, Side::Right, name.0, text(theme::SMALL, name.1));
                }
            }
            8.0 * theme::ROW
        });
        if let Some(color) = paint {
            show.mask = true;
            self.paint_mask(color);
        }
        if show != self.depth.show {
            (self.depth.show, self.depth.met) = (show, None);
        }
        let foot = Area::new(area.x + 6.0, area.bottom() - 36.0, area.w - 12.0, 28.0);
        let small = text(theme::SMALL, theme::QUIET);
        let waiting = self.depth.waiting();
        if waiting > 0 {
            let s = if waiting == 1 { "model" } else { "models" };
            let note = format!("Reading {waiting} {s}…");
            self.ui.text(foot.inset(6.0, 0.0), Side::Left, &note, small);
            return;
        }
        let missing = self.depth.without_model();
        if missing.is_empty() {
            return;
        }
        let r = self.ui.sense(id("without model"), foot);
        if r.hovered {
            self.ui.fill(foot, theme::SMALL_RADIUS, theme::HOVER);
        }
        let s = if missing.len() == 1 { "body is an estimate" } else { "bodies are estimates" };
        let note = format!("{} {s}", missing.len());
        self.ui.text(foot.inset(6.0, 0.0), Side::Left, &note, small);
        self.ui.text(foot.inset(6.0, 0.0), Side::Right, "Select", text(theme::SMALL, theme::FAINT));
        if r.clicked {
            self.select(missing.into_iter().map(Target::Part).collect());
        }
    }
}

/// The folder in which models are kept once they are read, as that can take seconds.
pub fn models_folder() -> Option<PathBuf> {
    let dir = |name| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = if cfg!(windows) {
        dir("LOCALAPPDATA")?
    } else if cfg!(target_os = "macos") {
        dir("HOME")?.join("Library/Caches")
    } else {
        dir("XDG_CACHE_HOME").or_else(|| Some(dir("HOME")?.join(".cache")))?
    };
    Some(base.join("ecad").join("models"))
}
