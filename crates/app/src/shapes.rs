//! The shape of the board: a few to choose from, with sizes one types. It is shown on the board
//! before it is taken. A board that we made is made again in its new shape.

use crate::app::{App, Command};
use crate::document::{Document, Target};
use crate::facts::Unit;
use crate::icons::Icon;
use crate::input::Key;
use crate::layers::Made;
use crate::line::Line;
use crate::measure;
use crate::sketch::Sketch;
use crate::theme;
use crate::ui::{Area, Side, TextStyle, id, text};
use ecad_board::{Board, Edit, EditError, Layer};
use ecad_geom::{MM, Nm, Pt, Rect, pt};
use ecad_outline::{Form, Found, Kind, Path, find, put, room};
use ecad_scene::Source;
use ecad_sexpr::NodeId;
use ecad_shape::closed::board_area;
use std::sync::{Arc, Weak};

const DRAW: &str = "Draw the board's outline";
const CHANGE: &str = "Change the shape of the board";
/// A new board that has no parts yet, in square millimetres.
const USUAL: f64 = 2000.0;
/// Between a new board and the parts that wait below it.
const ABOVE: Nm = 10 * MM;
const CURVES: Nm = 10_000;
const FIELD: f32 = 86.0;
const BODY: TextStyle = text(theme::BODY, theme::TEXT);
const QUIET: TextStyle = text(theme::BODY, theme::QUIET);

/// The shape that is chosen, and what it is compared with.
pub(crate) struct Shaping {
    /// Of this state of the board.
    board: Weak<Board>,
    found: Option<Found>,
    /// `None` while the board keeps a shape of its own.
    form: Option<Form>,
    center: Pt,
    /// A new board ends here, as its parts wait below.
    bottom: Option<Nm>,
    /// How many square millimetres the board has now, and its parts need.
    has: f64,
    needs: f64,
    /// The size that is typed.
    typing: Option<(usize, Line)>,
}

/// What was pressed in the panel.
enum Pressed {
    Kind(Kind),
    Type(usize),
    Corner,
    Fit,
    Take,
    Close,
}

fn icon(kind: Kind) -> Icon {
    match kind {
        Kind::Rectangle => Icon::Rectangle,
        Kind::Rounded => Icon::Rounded,
        Kind::Circle => Icon::Circle,
        Kind::Ring => Icon::Ring,
        Kind::Ell => Icon::Ell,
    }
}

/// The sizes of a shape by the rows they stand in: across and down in one.
fn rows(kind: Kind) -> &'static [(&'static str, &'static [usize])] {
    match kind {
        Kind::Rectangle => &[("Size", &[0, 1])],
        Kind::Rounded => &[("Size", &[0, 1]), ("Corner radius", &[2])],
        Kind::Circle => &[("Diameter", &[0])],
        Kind::Ring => &[("Diameter", &[0]), ("Hole", &[1])],
        Kind::Ell => &[("Size", &[0, 1]), ("Cut out", &[2, 3]), ("Corner radius", &[4])],
    }
}

fn mm2(nm2: f64) -> f64 {
    nm2 / f64::from(MM) / f64::from(MM)
}

/// An area in words, as exact as one can picture it.
fn area_of(mm2: f64, unit: Unit) -> String {
    let (v, name) = match unit {
        Unit::Millimetre => (mm2 / 100.0, "cm²"),
        _ => (mm2 / 645.16, "in²"),
    };
    if v < 10.0 { format!("{v:.1} {name}") } else { format!("{v:.0} {name}") }
}

impl Shaping {
    pub fn of(doc: &Document) -> Shaping {
        let board = &doc.board;
        let found = find(board);
        let needs = room(board);
        let has = found.as_ref().map_or(0.0, |f| match f.form {
            Some(form) => form.area(),
            None => mm2(board_area(board, CURVES).area.area().abs()),
        });
        let form = match &found {
            Some(f) => f.form,
            None => {
                let area = if needs > 0.0 { needs } else { USUAL };
                Some(Form::with_room(Kind::Rectangle, area))
            }
        };
        let center = found.as_ref().map(Found::center);
        let mut new = Shaping {
            board: Arc::downgrade(board),
            found,
            form,
            center: center.unwrap_or_default(),
            bottom: None,
            has,
            needs,
            typing: None,
        };
        if center.is_none() {
            new.center_on(doc);
        }
        new
    }

    /// A new board goes around parts that were placed by hand, and above those that wait.
    fn center_on(&mut self, doc: &Document) {
        let round = |v: Nm| (f64::from(v) / f64::from(MM)).round() as Nm * MM;
        let boxes = (0..doc.board.footprints.len() as u32).map(|i| doc.body(i));
        let parts = boxes.fold(Rect::EMPTY, |a, b| a.union(b));
        let around = if parts.is_empty() { doc.outline() } else { parts };
        let middle = crate::change::middle(around);
        self.center = pt(round(middle.x), round(middle.y));
        if parts.is_empty() {
            return;
        }
        if ecad_update::wait(&doc.board) {
            self.bottom = Some(round(parts.min.y - ABOVE));
        } else if let Some(form) = self.form {
            let (w, h) = (parts.size().0 as Nm + 4 * MM, parts.size().1 as Nm + 4 * MM);
            let (own_w, own_h) = form.extent();
            self.form = Some(form.pulled(round(w).max(own_w), round(h).max(own_h)));
        }
    }

    fn center_of(&self, form: &Form) -> Pt {
        let y = self.bottom.map_or(self.center.y, |b| b - form.extent().1 / 2);
        pt(self.center.x, y)
    }

    /// Whether the board has this shape already.
    fn is_same(&self) -> bool {
        self.found.as_ref().is_some_and(|f| f.form == self.form)
    }

    /// The shape between two corners that were clicked on, and its middle.
    fn pulled(&self, a: Pt, b: Pt) -> Option<(Form, Pt)> {
        if a.x == b.x || a.y == b.y {
            return None;
        }
        let base = self.form.unwrap_or_else(|| Form::with_room(Kind::Rectangle, USUAL));
        let form = base.pulled((b.x - a.x).abs(), (b.y - a.y).abs());
        let (w, h) = form.extent();
        Some((form, a + pt((b.x - a.x).signum() * (w / 2), (b.y - a.y).signum() * (h / 2))))
    }

    fn choose(&mut self, kind: Kind) {
        let old = self.found.as_ref().and_then(|f| f.form).filter(|f| f.kind() == kind);
        let area = self.form.map_or(self.has.max(self.needs), |f| f.area());
        self.form = Some(old.unwrap_or_else(|| Form::with_room(kind, area)));
    }
}

impl Sketch {
    /// The shape that is to be drawn, and its middle.
    fn next_shape(&self) -> Option<(Form, Pt)> {
        let shape = self.shape.as_ref()?;
        match self.all()[..] {
            [] => shape.form.map(|f| (f, shape.center_of(&f))),
            [a, b, ..] => shape.pulled(a, b),
            [_] => None,
        }
    }

    pub(crate) fn shape_items(&self) -> Vec<String> {
        let is_shown = self.is_busy() || self.shape.as_ref().is_some_and(|s| !s.is_same());
        let next = self.next_shape().filter(|_| is_shown);
        let paths = next.map_or(Vec::new(), |(form, center)| form.paths(center));
        paths.iter().flat_map(Path::items).collect()
    }

    /// How large it is while it is pulled open.
    pub(crate) fn shape_size(&self, unit: Unit) -> Option<String> {
        let (form, _) = self.next_shape()?;
        let (w, h) = form.extent();
        Some(match form {
            Form::Circle { .. } | Form::Ring { .. } => {
                format!("Diameter {}", unit.length(f64::from(w)))
            }
            _ => unit.size_of(w, h),
        })
    }
}

/// Draws this edge in place of the one there is. Gives the new drawings and how many holes in the
/// board are lost.
fn draw(e: &mut Edit, form: &Form, center: Pt) -> Result<(Vec<NodeId>, usize), EditError> {
    let old = find(e.board());
    put(e, old.as_ref(), &form.paths(center), false)
}

/// How many parts have a pad that is not on the board.
fn outside(board: &Board) -> usize {
    let closed = board_area(board, CURVES);
    let is_out =
        |f: &&ecad_board::Footprint| f.pads.iter().any(|p| !closed.area.contains(p.position));
    if closed.is_good { board.footprints.iter().filter(is_out).count() } else { 0 }
}

impl App {
    pub(crate) fn shaping(&self) -> Option<&Shaping> {
        self.drawing.as_ref()?.sketch.as_ref()?.shape.as_ref()
    }

    fn shaping_mut(&mut self) -> Option<&mut Shaping> {
        self.drawing.as_mut()?.sketch.as_mut()?.shape.as_mut()
    }

    /// Whether a size of the board is being typed.
    pub(crate) fn types_size(&self) -> bool {
        self.shaping().is_some_and(|s| s.typing.is_some())
    }

    /// The shape that is chosen for the board, while the tool for that is in use.
    pub fn board_shape(&self) -> Option<Form> {
        self.shaping()?.form
    }

    /// Chooses a kind of shape, with sizes that have as much room as the one before.
    pub fn choose_shape(&mut self, kind: Kind) {
        if let Some(s) = self.shaping_mut() {
            s.choose(kind);
            s.typing = None;
        }
        self.try_shape();
    }

    /// Shows the shape, all of it.
    fn try_shape(&mut self) {
        self.try_sketch();
        let next = self.drawing.as_ref().and_then(|d| d.sketch.as_ref()?.next_shape());
        let (Some((form, c)), Some(doc)) = (next, &self.doc) else { return };
        let (w, h) = form.extent();
        let half = pt(w / 2, h / 2);
        let edge = Rect { min: c - half, max: c + half };
        let [left, top, right, bottom] = self.insets();
        let [w, h] = self.camera.size();
        let is_seen = |p: Pt| {
            let [x, y] = self.camera.to_screen([p.x as f64, p.y as f64]);
            (left..w - right).contains(&x) && (top..h - bottom).contains(&y)
        };
        if !(is_seen(edge.min) && is_seen(edge.max)) {
            let all = edge.union(doc.outline());
            self.camera.fly(all, self.insets(), 1.0);
        }
    }

    /// Whether what is selected is the edge of the board, or some of it.
    pub(crate) fn has_edge(&self) -> bool {
        let Some(doc) = self.doc.as_ref().filter(|d| !d.is_schematic()) else { return false };
        let is_edge = |t: &Target| match *t {
            Target::Item(i) => match doc.scene.items[i as usize].source {
                Source::Shape(s) => doc.board.shapes[s as usize].layers.contains(Layer::EDGE),
                _ => false,
            },
            _ => false,
        };
        !doc.selection.is_empty() && doc.selection.iter().all(is_edge)
    }

    /// Lets one type a size.
    pub(crate) fn type_size(&mut self, size: usize) {
        let unit = self.unit;
        let Some(s) = self.shaping_mut() else { return };
        let Some(&(_, now)) = s.form.map(|f| f.sizes()).as_ref().and_then(|all| all.get(size))
        else {
            return;
        };
        s.typing = Some((size, Line::new(unit.length(f64::from(now)))));
    }

    /// Hands what was typed to the field.
    fn size_typed(&mut self) {
        if !self.types_size() || self.ui.blocked {
            return;
        }
        let typed = std::mem::take(&mut self.ui.input.text);
        let keys = std::mem::take(&mut self.ui.input.keys);
        let mods = self.ui.input.mods;
        if let Some((_, line)) =
            self.shaping_mut().and_then(|s| s.typing.as_mut()).filter(|_| !typed.is_empty())
        {
            line.insert(&typed);
        }
        for key in keys {
            let Some(s) = self.shaping_mut() else { return };
            let Some(size) = s.typing.as_ref().map(|t| t.0) else { return };
            match key {
                Key::Escape => s.typing = None,
                Key::Enter => drop(self.settle_size()),
                Key::Tab => {
                    if self.settle_size() {
                        let kind = self.board_shape().map_or(Kind::Circle, |f| f.kind());
                        let count: usize = rows(kind).iter().map(|r| r.1.len()).sum();
                        let next = if mods.shift { size + count - 1 } else { size + 1 };
                        self.type_size(next % count);
                    }
                }
                key => {
                    if let Some((_, line)) = &mut s.typing {
                        line.key(key, mods);
                    }
                }
            }
        }
    }

    /// Takes the size that was typed. Gives `false` if there can't be one like that.
    fn settle_size(&mut self) -> bool {
        let unit = self.unit;
        let Some(s) = self.shaping_mut() else { return true };
        let Some((size, line)) = &s.typing else { return true };
        let (words, Some(form)) = (line.text().trim(), s.form) else { return true };
        let new = match measure::length(words, unit) {
            Some(to) => form.with(*size, to),
            None => Err(format!("\u{201c}{words}\u{201d} is not a length, such as 25.4 mm")),
        };
        match new {
            Ok(form) => {
                (s.form, s.typing) = (Some(form), None);
                self.try_shape();
                true
            }
            Err(why) => {
                self.tell(why, true);
                false
            }
        }
    }

    /// Gives the board the shape that is shown.
    pub fn take_shape(&mut self) {
        if !self.settle_size() || self.refuses() || self.whole_is_in_the_way() {
            return;
        }
        let Some(s) = self.drawing.as_ref().and_then(|d| d.sketch.as_ref()) else { return };
        let is_new = s.shape.as_ref().is_some_and(|s| s.found.is_none());
        let is_same = !s.is_busy() && s.shape.as_ref().is_some_and(Shaping::is_same);
        let next = s.next_shape();
        let (made, layers) = (self.made(), self.own_layers());
        self.drop_tool();
        let Some((form, center)) = next.filter(|_| !is_same) else { return };
        let label = if is_new { DRAW } else { CHANGE };
        match made {
            Some(Made::Whole(again)) => {
                let edge = |b: &mut Board| b.edit(label, |e| draw(e, &form, center)).map(drop);
                if let Err(e) = self.make_in_shape(again, edge, layers) {
                    self.tell(format!("{label} did not work: {e}"), true);
                }
            }
            Some(Made::Placed) => {
                self.run(Command::Undo);
                self.draw_shape(label, &form, center);
                self.run(Command::Arrange);
            }
            _ => self.draw_shape(label, &form, center),
        }
    }

    fn draw_shape(&mut self, label: &str, form: &Form, center: Pt) {
        let mut lost = 0;
        let had = self.doc.as_ref().map_or(0, |d| outside(&d.board));
        self.change(label, |e| {
            let (new, gone) = draw(e, form, center)?;
            lost = gone;
            Ok(Some(new))
        });
        let Some(doc) = self.doc.as_ref() else { return };
        let is_waiting = ecad_finish::is_open(&doc.board);
        let out = if is_waiting { 0 } else { outside(&doc.board).saturating_sub(had) };
        let keys = self.keys_for(Command::Arrange);
        match (out, lost) {
            (0, 0) => {}
            (0, 1) => self.tell("A hole in the board was outside of it and is gone".into(), false),
            (0, n) => {
                self.tell(format!("{n} drawings were outside of the board and are gone"), false)
            }
            (1, _) => self.tell(format!("1 part is outside now. {keys} places all anew"), true),
            (n, _) => self.tell(format!("{n} parts are outside now. {keys} places all anew"), true),
        }
    }

    /// The shapes to choose from, and the sizes of the one that is chosen.
    pub(crate) fn shape_panel(&mut self, area: Area) {
        self.size_typed();
        self.keep_shape_new();
        let made = self.made();
        let unit = self.unit;
        let Some(s) = self.drawing.as_mut().and_then(|d| d.sketch.as_mut()?.shape.as_mut()) else {
            return;
        };
        let ui = &mut self.ui;
        let (mut pressed, mut is_in_field) = (None, false);
        let mut rest = area;
        let head = rest.cut_top(62.0).inset(theme::PADDING, 0.0);
        let row = Area { y: head.y + 10.0, h: 18.0, ..head };
        ui.text(row, Side::Left, "Board edge", text(theme::SMALL, theme::QUIET));
        let close = Area::new(area.right() - 36.0, area.y + 8.0, 28.0, 28.0);
        if ui.icon_button("no shape", close, Icon::Close, false) {
            pressed = Some(Pressed::Close);
        }

        // The first picture stands in line with the words.
        let mut row = rest.cut_top(38.0).inset(theme::PADDING - 11.0, 2.0);
        let now = s.form.map(|f| f.kind());
        let mut name = now.map_or("A shape of its own", Kind::name);
        for kind in Kind::ALL {
            let place = row.cut_left(40.0).inset(1.0, 0.0);
            if ui.icon_button(kind.name(), place, icon(kind), now == Some(kind)) {
                pressed = Some(Pressed::Kind(kind));
            }
            if ui.hovers(place) {
                name = kind.name();
            }
        }
        // The name of the one under the pointer stands above them.
        let title = Area { y: head.y + 29.0, h: 22.0, w: head.w - 28.0, ..head };
        ui.text(title, Side::Left, name, text(theme::TITLE, theme::TEXT).semibold());
        rest.cut_top(6.0);

        let sizes = s.form.map_or(Vec::new(), |f| f.sizes());
        let shown = s.form.map_or(&[][..], |f| rows(f.kind()));
        let mut fields = Vec::new();
        for (label, in_row) in shown {
            let mut row = rest.cut_top(theme::BUTTON + 2.0).inset(theme::PADDING, 1.0);
            let first = fields.len();
            for (n, i) in in_row.iter().enumerate().rev() {
                fields.insert(first, (*i, row.cut_right(FIELD)));
                if n > 0 {
                    ui.text(row.cut_right(18.0), Side::Center, "×", QUIET);
                }
            }
            ui.text(row, Side::Left, label, QUIET);
            if let ("Cut out", Some(Form::Ell { corner, .. })) = (*label, s.form) {
                let mut row = rest.cut_top(theme::BUTTON + 2.0).inset(theme::PADDING, 1.0);
                let place = row.cut_right(2.0 * FIELD + 18.0);
                ui.text(row, Side::Left, "At the", QUIET);
                if ui.side_button("corner", place, corner.name()) {
                    pressed = Some(Pressed::Corner);
                }
            }
        }
        for (i, field) in fields {
            let size = sizes[i].1;
            let r = ui.sense(id(("board size", i)), field);
            let types = s.typing.as_mut().filter(|t| t.0 == i);
            let edge = if types.is_some() { ui.light } else { theme::CONTROL };
            ui.frame(field, theme::SMALL_RADIUS, theme::FIELD, edge);
            let inner = field.inset(8.0, 0.0);
            if let Some((_, line)) = types {
                is_in_field = r.hovered;
                ui.typed(id("board size typed"), inner, line, 20.0, BODY);
            } else {
                ui.text(inner, Side::Left, &unit.length(f64::from(size)), BODY);
                if r.clicked {
                    pressed = Some(Pressed::Type(i));
                }
            }
        }
        rest.cut_top(6.0);

        let has = s.form.map_or(s.has, |f| f.area());
        let (own, need) = (area_of(has, unit), area_of(s.needs, unit));
        let is_tight = s.needs > has * 1.02;
        let words = match (s.needs > 0.0, is_tight) {
            (false, _) => own,
            (_, false) => format!("{own}. The parts need about {need}."),
            (_, true) => format!("{own}, but the parts need about {need}."),
        };
        let color = if is_tight { theme::WARNING } else { theme::QUIET };
        let style = text(theme::SMALL, color);
        for line in ui.wrapped(&words, area.w - 2.0 * theme::PADDING, 3, style) {
            ui.text(rest.cut_top(18.0).inset(theme::PADDING, 0.0), Side::Left, &line, style);
        }
        if is_tight && s.form.is_some() {
            rest.cut_top(4.0);
            let row = rest.cut_top(theme::BUTTON).inset(theme::PADDING, 0.0);
            if ui.side_button("fit the parts", row, "Make room for the parts") {
                pressed = Some(Pressed::Fit);
            }
        }
        rest.cut_top(8.0);
        if s.form.is_some() && !s.is_same() {
            let label = match (&made, s.found.is_some()) {
                (Some(Made::Whole(_) | Made::Placed), _) => "Make the board again",
                (_, true) => "Take this shape",
                (_, false) => "Draw it",
            };
            let row = rest.cut_top(theme::BUTTON).inset(theme::PADDING, 0.0);
            if ui.main_button(label, row) {
                pressed = Some(Pressed::Take);
            }
        }

        match pressed {
            None => {
                // A click elsewhere takes what was typed.
                let is_left = self.ui.input.pressed.is_some() && !is_in_field;
                if is_left && self.types_size() && !self.settle_size() {
                    self.shaping_mut().into_iter().for_each(|s| s.typing = None);
                }
            }
            Some(Pressed::Close) => drop(self.drop_tool()),
            Some(Pressed::Kind(kind)) => self.choose_shape(kind),
            Some(Pressed::Type(i)) => {
                if self.settle_size() {
                    self.type_size(i);
                }
            }
            Some(Pressed::Corner) => {
                if let Some(Form::Ell { corner, .. }) =
                    self.shaping_mut().and_then(|s| s.form.as_mut())
                {
                    *corner = corner.next();
                }
                self.try_sketch();
            }
            Some(Pressed::Fit) => {
                if let Some(s) = self.shaping_mut() {
                    s.form = s.form.map(|f| f.grown_to(s.needs));
                }
                self.try_shape();
            }
            Some(Pressed::Take) => self.take_shape(),
        }
    }

    /// Looks at the board anew if it has changed, such as by an undo.
    fn keep_shape_new(&mut self) {
        let (Some(s), Some(doc)) = (self.shaping(), &self.doc) else { return };
        if s.board.ptr_eq(&Arc::downgrade(&doc.board)) {
            return;
        }
        let new = Shaping::of(doc);
        if let Some(s) = self.shaping_mut() {
            *s = new;
        }
        self.try_sketch();
    }
}
