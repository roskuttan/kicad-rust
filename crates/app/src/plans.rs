//! An outline from a drawing of the case: all its closed lines are shown on the board, and one
//! chooses with clicks which of them is the board and which are holes.

use crate::app::{App, Command, REACH, Request};
use crate::camera::Point;
use crate::document::Document;
use crate::theme;
use ecad_geom::{Pt, Rect, pt};
use ecad_outline::{Path, Plan, UNITS};
use ecad_poly::{Ring, edges};

/// Drawings with more edges than this are not drawn line by line.
const MOST: usize = 30_000;
/// A line within the board with this much of its area is rather the board itself than a hole.
const LARGE: f64 = 0.33;

pub(crate) struct Planned {
    pub name: String,
    pub plan: Plan,
    /// What is cut, in its place on the board.
    pub paths: Result<Vec<Path>, String>,
    /// The lines of that, to draw them.
    cut: Vec<Ring>,
    /// From the drawing to the board.
    by: Pt,
    /// The line under the pointer.
    over: Option<usize>,
}

/// What a click on a line does.
#[derive(Clone, Copy, PartialEq)]
enum Click {
    Board,
    Hole,
    NoHole,
}

impl Planned {
    pub fn new(name: String, plan: Plan) -> Planned {
        Planned {
            name,
            plan,
            paths: Err(String::new()),
            cut: Vec::new(),
            by: Pt::default(),
            over: None,
        }
    }

    /// Works out what is cut, with the middle of the board here.
    pub fn renew(&mut self, center: Pt) {
        self.by = center - self.plan.center();
        self.paths = self.plan.paths_at(center);
        self.cut = self.paths.iter().flatten().map(Path::ring).collect();
    }

    /// Where all of the drawing lies on the board.
    pub fn bounds(&self) -> Rect {
        let all = self.plan.drawing.loops.iter().map(|l| l.path.bounds());
        let r = all.fold(Rect::EMPTY, Rect::union);
        Rect { min: r.min + self.by, max: r.max + self.by }
    }

    /// Without the holes, in square millimetres.
    pub fn area(&self) -> f64 {
        let areas = self.paths.iter().flatten().map(Path::area);
        areas.enumerate().map(|(i, a)| if i == 0 { a } else { -a }).sum()
    }

    fn click(&self, line: usize) -> Option<Click> {
        let p = &self.plan;
        let loops = &p.drawing.loops;
        if line == p.board {
            return None;
        }
        Some(if !p.is_within(line) || loops[line].area > LARGE * loops[p.board].area {
            Click::Board
        } else if p.holes.contains(&line) {
            Click::NoHole
        } else {
            Click::Hole
        })
    }

    /// The nearest line, no farther away than this.
    fn near(&self, at: Pt, reach: f64) -> Option<usize> {
        let p = at - self.by;
        let loops = self.plan.drawing.loops.iter().enumerate();
        let far = |ring: &Ring| edges(ring).map(|e| e.distance_sq_to(p)).min();
        let all = loops.filter_map(|(i, l)| Some((far(&l.ring)?, i)));
        all.min().filter(|n| (n.0 as f64).sqrt() <= reach).map(|n| n.1)
    }

    /// The unit it is drawn in, and whether we only think so.
    pub fn unit(&self) -> String {
        let d = &self.plan.drawing;
        let name = UNITS.iter().find(|u| u.1 == d.unit).map_or("?", |u| u.0);
        if d.is_guess { format!("{name}, I think") } else { name.to_owned() }
    }

    /// What was left out or mended.
    pub fn notes(&self) -> Option<String> {
        let d = &self.plan.drawing;
        let gaps = match d.mended {
            0 => String::new(),
            1 => "Closed a small gap. ".to_owned(),
            n => format!("Closed {n} small gaps. "),
        };
        let open = match d.open {
            0 => String::new(),
            1 => "1 line closes nothing and is left out.".to_owned(),
            n => format!("{n} lines close nothing and are left out."),
        };
        let all = gaps + &open;
        (!all.is_empty()).then_some(all)
    }
}

/// Whether this is a drawing of a case.
pub(crate) fn is_drawing(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dxf"))
}

impl App {
    /// Asks for a drawing.
    pub(crate) fn choose_drawing(&mut self) {
        let folder = self.doc.as_ref().and_then(|d| d.path.parent()).map(Into::into);
        self.requests.push(Request::ChooseDrawing(folder));
    }

    /// Shows a drawing on the board, so that its lines can become the edge.
    pub fn open_drawing(&mut self, path: &std::path::Path) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let read = std::fs::read(path).map_err(|e| e.to_string());
        let plan = match read.and_then(|bytes| Plan::read(&bytes)) {
            Ok(plan) => plan,
            Err(why) => return self.tell(format!("{name}: {why}"), true),
        };
        if self.on_schematic() {
            self.run(Command::Switch);
        }
        if self.doc.as_ref().is_none_or(|d| d.is_schematic()) {
            let what = "Open the board first, then the drawing for its edge";
            return self.tell(what.to_owned(), true);
        }
        if self.in_space() {
            self.run(Command::Space);
        }
        if self.shaping().is_none() {
            self.run(Command::Outline);
        }
        if let Some(s) = self.shaping_mut() {
            s.take_plan(Planned::new(name, plan));
            let all = s.plan().map_or(Rect::EMPTY, Planned::bounds);
            self.try_shape();
            // All that one can choose from.
            let board = self.doc.as_ref().map_or(Rect::EMPTY, Document::outline);
            self.camera.fly(all.union(board), self.insets(), 1.0);
        }
    }

    /// The drawing that is shown.
    pub fn drawing_shown(&self) -> Option<&Plan> {
        Some(&self.shaping()?.plan()?.plan)
    }

    pub(crate) fn has_plan(&self) -> bool {
        self.drawing_shown().is_some()
    }

    /// Changes the plan and shows what becomes of it.
    pub(crate) fn with_plan(&mut self, f: impl FnOnce(&mut Plan)) {
        if let Some(s) = self.shaping_mut() {
            s.change_plan(f);
            self.try_shape();
        }
    }

    /// The same drawing in the next unit in which it is no larger than a board can be.
    pub(crate) fn next_unit(&mut self) {
        let Some(plan) = self.drawing_shown() else { return };
        let now = UNITS.iter().position(|u| u.1 == plan.drawing.unit).unwrap_or(0);
        let others = (1..=UNITS.len()).map(|i| UNITS[(now + i) % UNITS.len()].1);
        // Neither a speck.
        let is_one = |p: &Plan| p.drawing.loops.first().is_some_and(|l| l.area > 1.0);
        let new = others.filter_map(|u| plan.in_unit(u).ok()).find(is_one);
        if let Some(new) = new {
            self.with_plan(|p| *p = new);
        }
    }

    /// Follows the pointer.
    pub(crate) fn plan_to(&mut self, p: Point) {
        let [x, y] = self.camera.to_board(p);
        let reach = 2.0 * REACH * f64::from(self.ui.scale) / self.camera.scale();
        let at = pt(ecad_geom::round(x), ecad_geom::round(y));
        if let Some(plan) = self.shaping_mut().and_then(|s| s.plan_mut()) {
            plan.over = plan.near(at, reach);
        }
    }

    pub(crate) fn plan_down(&mut self, p: Point) {
        self.plan_to(p);
        let Some(planned) = self.shaping().and_then(|s| s.plan()) else { return };
        let Some(line) = planned.over else { return };
        let Some(click) = planned.click(line) else { return };
        self.with_plan(|p| match click {
            Click::Board => p.choose(line),
            Click::Hole => drop(p.holes.insert(line)),
            Click::NoHole => drop(p.holes.remove(&line)),
        });
    }

    /// Says what a click does.
    pub(crate) fn plan_words(&self) -> Option<String> {
        let planned = self.shaping()?.plan()?;
        let what = match planned.over.map(|l| (l, planned.click(l))) {
            None => "Click on the line that is the board, or on a hole to leave it out",
            Some((_, None)) => "This is the board",
            Some((_, Some(Click::Board))) => "Click to take this line as the board",
            Some((_, Some(Click::NoHole))) => "Click to leave this hole out",
            Some((_, Some(Click::Hole))) => "Click to cut this out",
        };
        let size = planned.over.map(|l| {
            let (w, h) = planned.plan.drawing.loops[l].path.bounds().size();
            self.unit.size_of(w as i32, h as i32) + "   "
        });
        Some(size.unwrap_or_default() + what)
    }

    /// All lines of the drawing, with those that are cut above them.
    pub(crate) fn plan_lines(&mut self) {
        let Some(planned) = self.shaping().and_then(|s| s.plan()) else { return };
        let loops = &planned.plan.drawing.loops;
        if loops.iter().map(|l| l.ring.len()).sum::<usize>() > MOST {
            return;
        }
        let k = f64::from(self.ui.scale);
        let mut lines = Vec::new();
        let at =
            |p: Pt| self.camera.to_screen([f64::from(p.x), f64::from(p.y)]).map(|v| (v / k) as f32);
        let mut add = |ring: &Ring, by: Pt, width: f32, color| {
            lines.extend(edges(ring).map(|e| (at(e.a + by), at(e.b + by), width, color)));
        };
        loops.iter().for_each(|l| add(&l.ring, planned.by, 1.0, theme::QUIET));
        planned.cut.iter().for_each(|ring| add(ring, Pt::default(), 2.0, self.ui.light));
        if let Some(l) = planned.over {
            add(&loops[l].ring, planned.by, 3.0, theme::TEXT);
        }
        for (a, b, width, color) in lines {
            self.ui.line(a, b, width, color);
        }
    }

    /// What the panel says about the size.
    pub(crate) fn plan_size(&self) -> Option<String> {
        let planned = self.shaping()?.plan()?;
        let edge = planned.paths.as_ref().ok()?.first()?.bounds();
        let (w, h) = edge.size();
        Some(self.unit.size_of(w as i32, h as i32))
    }
}
