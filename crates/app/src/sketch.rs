//! Tools that draw on boards: lines, shapes, text, the board's outline and areas of copper.

use crate::app::App;
use crate::camera::Point;
use crate::document::Document;
use crate::drawing::{Drawing, Tool, Words};
use crate::facts::Unit;
use crate::input::Key;
use crate::shapes::Shaping;
use crate::ui::Area;
use ecad_board::{Board, EditError, Layer, NetId, Shape, Zone};
use ecad_edit::values::{quoted, set_value};
use ecad_geom::{Angle, Geometry, Pt, Rect, format_mm, pt};
use ecad_scene::{Scene, Surface};
use ecad_sexpr::NodeId;

/// How near the pointer has to come to jump to the end of a line, in points.
const PULL: f64 = 9.0;

/// What is being drawn on a board.
pub(crate) struct Sketch {
    pub layer: Layer,
    /// What an area of copper is joined to.
    net: String,
    corners: Vec<Pt>,
    at: Option<Pt>,
    /// The pointer has jumped to something.
    caught: bool,
    /// Places that the pointer jumps to. Found when they are first needed.
    ends: Option<Vec<Pt>>,
    /// How it will look.
    pub shown: Option<Scene>,
    /// The layer that was on top before.
    before: Option<Surface>,
    /// The shape that the board gets, for its edge.
    pub shape: Option<Shaping>,
}

impl Tool {
    pub(crate) fn is_for_boards(self) -> bool {
        use Tool::*;
        matches!(
            self,
            Track
                | Lengths
                | Fanout
                | Line
                | Arc
                | Rectangle
                | Circle
                | Polygon
                | Outline
                | Zone
                | BoardText
        )
    }

    /// How many clicks it takes. `None` if one can go on for as long as one likes.
    fn clicks(self) -> Option<usize> {
        match self {
            Tool::Line | Tool::Polygon | Tool::Zone => None,
            Tool::Arc => Some(3),
            _ => Some(2),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Tool::Arc => "Draw an arc",
            Tool::Rectangle => "Draw a rectangle",
            Tool::Circle => "Draw a circle",
            Tool::Polygon => "Draw a filled shape",
            Tool::Outline => "Draw the board's outline",
            Tool::Zone => "Fill an area with copper",
            Tool::BoardText => "Write a text",
            _ => "Draw a line",
        }
    }
}

/// Of a line that nobody has given a width.
fn width_on(layer: Layer) -> &'static str {
    match layer {
        l if l.is_copper() => "0.2",
        Layer::EDGE | Layer::F_COURTYARD | Layer::B_COURTYARD => "0.05",
        Layer::F_SILK | Layer::B_SILK => "0.12",
        _ => "0.1",
    }
}

fn xy(p: Pt) -> String {
    format!("{} {}", format_mm(p.x), format_mm(p.y))
}

/// Whether three points lie on a line, so that no circle goes through them.
fn in_line(a: Pt, b: Pt, c: Pt) -> bool {
    let (u, v) = (b - a, c - a);
    u.x as i128 * v.y as i128 == u.y as i128 * v.x as i128
}

/// Writes down what these corners make, as in a file. An unfinished area is only lines.
fn items(tool: Tool, corners: &[Pt], layer: Layer, priority: u32) -> Vec<String> {
    let mut all = corners.to_vec();
    all.dedup();
    let (on, width) = (quoted(&layer.name()), width_on(layer));
    let end = |fill: &str| {
        format!("(stroke (width {width}) (type solid)) {fill} (layer {on}))").replace("  ", " ")
    };
    let line = |w: &[Pt]| format!("(gr_line (start {}) (end {}) {}", xy(w[0]), xy(w[1]), end(""));
    let points = || all.iter().map(|p| format!("(xy {})", xy(*p))).collect::<Vec<_>>().join(" ");
    match (tool, all.as_slice()) {
        (_, [] | [_]) => Vec::new(),
        (Tool::Rectangle, &[a, b]) if a.x != b.x && a.y != b.y => {
            vec![format!("(gr_rect (start {}) (end {}) {}", xy(a), xy(b), end("(fill none)"))]
        }
        (Tool::Circle, &[a, b]) => {
            vec![format!("(gr_circle (center {}) (end {}) {}", xy(a), xy(b), end("(fill none)"))]
        }
        (Tool::Arc, &[a, b, m]) if !in_line(a, b, m) => {
            vec![format!("(gr_arc (start {}) (mid {}) (end {}) {}", xy(a), xy(m), xy(b), end(""))]
        }
        (Tool::Arc, &[a, b, _]) => vec![line(&[a, b])],
        (Tool::Polygon, [_, _, _, ..]) => {
            vec![format!("(gr_poly (pts {}) {}", points(), end("(fill solid)"))]
        }
        (Tool::Zone, [_, _, _, ..]) => {
            let priority = match priority {
                0 => String::new(),
                n => format!("(priority {n}) "),
            };
            vec![format!(
                "(zone (net 0) (net_name \"\") (layer {on}) (hatch edge 0.5) {priority}\
                 (connect_pads (clearance 0.5)) (min_thickness 0.25) \
                 (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts {})))",
                points()
            )]
        }
        (_, all) => all.windows(2).map(line).collect(),
    }
}

fn text_item(words: &Words, layer: Layer) -> String {
    let said = words.said();
    if said.trim().is_empty() {
        return String::new();
    }
    let (size, pen) = match layer {
        l if l.is_copper() => ("1.5", "0.3"),
        _ => ("1", "0.15"),
    };
    let mirror = if layer.is_back() { " mirror" } else { "" };
    format!(
        "(gr_text {} (at {} 0) (layer {}) (effects (font (size {size} {size}) (thickness {pen})) \
         (justify left bottom{mirror})))",
        quoted(said),
        xy(words.at),
        quoted(&layer.name()),
    )
}

/// Draws items on a board of their own.
fn picture(items: &[String], layer: Layer) -> Option<Scene> {
    let name = layer.name();
    let mut blank = crate::update::BLANK.to_owned();
    if !blank.contains(&format!("\"{name}\"")) {
        let more = format!("(layers ({} {} user)", layer.index(), quoted(&name));
        blank = blank.replacen("(layers", &more, 1);
    }
    let mut board = Board::parse(&blank).ok()?;
    let added = board.edit("", |e| {
        items.iter().try_for_each(|text| e.add(text).map(drop))?;
        Ok::<_, EditError>(())
    });
    added.ok()?;
    let mut scene = ecad_scene::build(&board);
    crate::edges::add(&board, &mut scene);
    Some(scene)
}

/// Where something drawn could be joined to.
fn ends_of(shape: &Shape, out: &mut Vec<Pt>) {
    match &shape.geometry {
        Geometry::Line(a, b) => out.extend([*a, *b]),
        Geometry::Rect { a, b, angle, .. } if *angle == Angle::ZERO => {
            out.extend([*a, *b, pt(a.x, b.y), pt(b.x, a.y)]);
        }
        Geometry::Circle { center, .. } | Geometry::Ellipse { center, .. } => out.push(*center),
        Geometry::Arc(arc) => out.extend([arc.start, arc.end]),
        Geometry::Bezier(p) => out.extend([p[0], p[3]]),
        _ => {}
    }
}

/// Whether a net is ground, by its name.
fn is_ground(net: &str) -> bool {
    let name = net.rsplit('/').next().unwrap_or(net).to_uppercase();
    name.contains("GND") || ["VSS", "GROUND", "0V"].contains(&name.as_str())
}

/// The net that an area is most likely for: ground, or else the one with the most pads.
fn likely_net(board: &Board) -> String {
    let mut count = vec![0; board.nets.len()];
    for pad in board.footprints.iter().flat_map(|f| &f.pads) {
        if let Some(n) = count.get_mut(pad.net.0 as usize).filter(|_| pad.net != NetId::NONE) {
            *n += 1;
        }
    }
    let most = (0..count.len())
        .filter(|&i| count[i] > 0)
        .max_by_key(|&i| (is_ground(&board.nets[i]), count[i], !i));
    most.map_or(String::new(), |i| board.nets[i].clone())
}

impl Sketch {
    pub fn is_busy(&self) -> bool {
        !self.corners.is_empty()
    }

    /// Forgets what is begun.
    pub fn clear(&mut self) {
        self.corners.clear();
        (self.shown, self.ends) = (None, None);
    }

    /// The corners so far and the pointer.
    pub(crate) fn all(&self) -> Vec<Pt> {
        let at = self.at.filter(|_| self.is_busy());
        self.corners.iter().copied().chain(at).collect()
    }

    /// The corners of the rectangle that is pulled open by its first corner.
    fn pulled(&self, tool: Tool) -> Option<Vec<Pt>> {
        let (&[a], Some(b)) = (self.corners.as_slice(), self.at) else { return None };
        let is_area = matches!(tool, Tool::Zone | Tool::Polygon);
        (is_area && a.x != b.x && a.y != b.y).then(|| vec![a, pt(b.x, a.y), b, pt(a.x, b.y)])
    }

    /// How large it is, for the status line.
    fn size(&self, tool: Tool, unit: Unit) -> Option<String> {
        let (&last, &first) = (self.corners.last()?, self.corners.first()?);
        let at = self.at?;
        let far = |a: Pt, b: Pt| (b.x as f64 - a.x as f64).hypot(b.y as f64 - a.y as f64);
        Some(match tool {
            Tool::Outline => self.shape_size(unit)?,
            Tool::Rectangle => {
                let side = |a: i32, b: i32| unit.length((a as f64 - b as f64).abs());
                format!("{} × {}", side(at.x, first.x), side(at.y, first.y))
            }
            Tool::Circle => format!("Radius {}", unit.length(far(first, at).round())),
            Tool::Arc if self.corners.len() > 1 => return None,
            _ => unit.length(far(last, at).round()),
        })
    }
}

impl App {
    fn sketch(&self) -> Option<&Sketch> {
        self.drawing.as_ref()?.sketch.as_ref()
    }

    fn sketch_mut(&mut self) -> Option<&mut Sketch> {
        self.drawing.as_mut()?.sketch.as_mut()
    }

    /// Takes up a tool for boards. The caller has put away the one before.
    pub(crate) fn take_sketch(&mut self, tool: Tool) {
        let Some(doc) = &self.doc else { return };
        let flipped = self.camera.flipped();
        let chosen = doc.selection.iter().map(|t| doc.net_of(*t)).find(|n| *n != NetId::NONE);
        let net = match chosen {
            Some(n) => doc.board.nets[n.0 as usize].clone(),
            None => likely_net(&doc.board),
        };
        let active = match doc.active {
            Some(Surface::Layer(l)) => Some(l),
            _ => None,
        };
        let layer = match tool {
            Tool::Outline => Layer::EDGE,
            Tool::Zone if flipped => active.filter(|l| l.is_copper()).unwrap_or(Layer::B_CU),
            Tool::Zone => active.filter(|l| l.is_copper()).unwrap_or(Layer::F_CU),
            _ if flipped => active.or(self.habits.layer).unwrap_or(Layer::B_SILK),
            _ => active.or(self.habits.layer).unwrap_or(Layer::F_SILK),
        };
        let shape = (tool == Tool::Outline).then(|| Shaping::of(doc));
        // From one tool to the next, what was there before the first one counts.
        let before = self.sketch().map_or(doc.active, |s| s.before);
        self.select(Vec::new());
        self.hover(None);
        self.drag = None;
        let sketch = Sketch {
            layer,
            net,
            corners: Vec::new(),
            at: None,
            caught: false,
            ends: None,
            shown: None,
            before,
            shape,
        };
        self.drawing = Some(Drawing::sketching(tool, sketch));
        if let Some(doc) = &mut self.doc {
            doc.list_all_layers(true);
        }
        self.keep_sketch_layer(false);
        if let Some(p) = self.pointer.filter(|_| !self.over_ui()) {
            self.sketch_to(p);
        }
    }

    /// Puts the layers back as they were. For a tool that was put away.
    pub(crate) fn end_sketch(&mut self, sketch: &Sketch) {
        if let Some(doc) = &mut self.doc {
            doc.active = sketch.before;
            doc.list_all_layers(false);
        }
        self.changed.selection = true;
    }

    /// Draws on the layer that was brought to the top, if `take` says that one was chosen and it
    /// is one for this tool. Otherwise shows the layer that is drawn on.
    pub(crate) fn keep_sketch_layer(&mut self, take: bool) {
        if self.laying().is_some() {
            return self.keep_track_layer(take);
        }
        let Some(d) = &mut self.drawing else { return };
        let (Some(s), Some(doc)) = (&mut d.sketch, &mut self.doc) else { return };
        let fits = |l: Layer| match d.tool {
            Tool::Outline => l == Layer::EDGE,
            Tool::Zone => l.is_copper(),
            _ => true,
        };
        match doc.active {
            Some(Surface::Layer(l)) if take && fits(l) => {
                s.layer = l;
                if d.tool != Tool::Zone {
                    self.habits.layer = Some(l);
                }
            }
            _ => doc.active = None,
        }
        let surface = Surface::Layer(s.layer);
        if doc.active != Some(surface) || !doc.is_visible(surface) {
            doc.active = None;
            doc.activate(surface);
        }
        self.try_sketch();
    }

    /// Where the pointer is: on the grid, or on the end of something near.
    fn sketch_spot(&mut self, p: Point) -> (Pt, bool) {
        let at = self.board_point(p);
        let mods = self.ui.input.mods;
        if mods.alt {
            return (at, false);
        }
        let reach = PULL * self.ui.scale as f64 / self.camera.scale();
        let step = self.snap_step();
        let (Some(d), Some(doc)) = (&mut self.drawing, &self.doc) else { return (at, false) };
        let tool = d.tool;
        let Some(s) = &mut d.sketch else { return (at, false) };
        let ends = s.ends.get_or_insert_with(|| {
            let mut all = Vec::new();
            doc.board.shapes.iter().for_each(|shape| ends_of(shape, &mut all));
            all
        });
        let far = |q: &Pt| (q.x as f64 - at.x as f64).hypot(q.y as f64 - at.y as f64);
        let first = s.corners.first().filter(|_| s.corners.len() > 2 && tool.clicks().is_none());
        let near = ends.iter().chain(first).copied().min_by(|a, b| far(a).total_cmp(&far(b)));
        if let Some(q) = near.filter(|q| far(q) <= reach) {
            return (q, true);
        }
        let round = |v: i32| crate::change::nearest(v as f64, step);
        let grid = pt(round(at.x), round(at.y));
        let from = s.corners.last().filter(|_| mods.shift && tool != Tool::Circle);
        (from.map_or(grid, |from| straight(*from, grid, tool)), false)
    }

    /// Follows the pointer.
    pub(crate) fn sketch_to(&mut self, p: Point) {
        if self.has_plan() {
            return self.plan_to(p);
        }
        if self.asks_for_words() {
            return;
        }
        let (at, caught) = self.sketch_spot(p);
        let Some(s) = self.sketch_mut() else { return };
        if s.at == Some(at) {
            return;
        }
        (s.at, s.caught) = (Some(at), caught);
        if s.is_busy() {
            self.try_sketch();
        }
    }

    /// Shows how it will look.
    pub(crate) fn try_sketch(&mut self) {
        let Some(d) = &mut self.drawing else { return };
        let Some(s) = &mut d.sketch else { return };
        let items = match &d.words {
            Some(words) => vec![text_item(words, s.layer)],
            None if s.shape.is_some() => s.shape_items(),
            None => {
                let pulled = s.pulled(d.tool).filter(|_| d.held);
                items(d.tool, &pulled.unwrap_or_else(|| s.all()), s.layer, 0)
            }
        };
        let items: Vec<String> = items.into_iter().filter(|i| !i.is_empty()).collect();
        let shown = (!items.is_empty()).then(|| picture(&items, s.layer)).flatten();
        if shown.is_some() || s.shown.is_some() {
            s.shown = shown;
            self.changed.selection = true;
        }
    }

    /// The button went down on the board.
    pub(crate) fn sketch_down(&mut self, p: Point) {
        if self.has_plan() {
            return self.plan_down(p);
        }
        self.sketch_to(p);
        let first = self.sketch().is_some_and(|s| !s.is_busy());
        let Some(d) = &mut self.drawing else { return };
        let Some(s) = &mut d.sketch else { return };
        let Some(at) = s.at else { return };
        if d.tool == Tool::BoardText {
            d.words = Some(Words::plain(at));
            return;
        }
        if !first {
            return self.sketch_corner();
        }
        s.corners.push(at);
        d.held = true;
        if d.tool == Tool::Zone
            && let Some(doc) = &self.doc
        {
            // What is under the first corner says what the area belongs to.
            let nets = self.pick(p).into_iter().map(|t| doc.net_of(t));
            let net = nets.into_iter().find(|n| *n != NetId::NONE);
            let name = net.map(|n| doc.board.nets[n.0 as usize].clone());
            if let (Some(name), Some(s)) = (name, self.sketch_mut()) {
                s.net = name;
            }
        }
    }

    pub(crate) fn sketch_up(&mut self) {
        let Some(d) = self.drawing.as_mut().filter(|d| d.held) else { return };
        d.held = false;
        let tool = d.tool;
        if let Some(s) = &mut d.sketch
            && let Some(corners) = s.pulled(tool)
        {
            s.corners = corners;
            return self.finish_sketch();
        }
        if d.sketch.as_ref().is_some_and(|s| s.at != s.corners.last().copied()) {
            self.sketch_corner();
        }
    }

    /// Puts a corner down, or ends the shape if this was the last one.
    fn sketch_corner(&mut self) {
        let Some(d) = &mut self.drawing else { return };
        let Some(s) = &mut d.sketch else { return };
        let Some(at) = s.at else { return };
        let again = s.corners.last() == Some(&at);
        let closed = s.corners.len() > 2 && s.corners[0] == at;
        match d.tool.clicks() {
            Some(_) if again => return,
            None if again => return self.finish_sketch(),
            None if closed && d.tool != Tool::Line => return self.finish_sketch(),
            _ => s.corners.push(at),
        }
        if closed || d.tool.clicks() == Some(s.corners.len()) {
            return self.finish_sketch();
        }
        self.try_sketch();
    }

    /// Puts what is drawn on the board.
    pub(crate) fn finish_sketch(&mut self) {
        let Some(d) = &self.drawing else { return };
        let (Some(s), Some(doc)) = (&d.sketch, &self.doc) else { return };
        if s.shape.is_some() {
            return self.take_shape();
        }
        let (tool, layer, net) = (d.tool, s.layer, s.net.clone());
        let few = matches!(tool, Tool::Polygon | Tool::Zone) && s.corners.len() < 3;
        let (priority, raised) = match tool {
            Tool::Zone if !few => priorities(doc, &s.corners, layer),
            _ => (0, Vec::new()),
        };
        let new = if few { Vec::new() } else { items(tool, &s.corners, layer, priority) };
        self.put_sketch(tool, layer, &net, &new, &raised);
    }

    /// Covers all of the board with copper.
    fn cover_board(&mut self) {
        let edge = self.doc.as_ref().map_or(Rect::EMPTY, Document::edge);
        let Some(s) = self.sketch_mut() else { return };
        if edge.is_empty() {
            return self.tell("Draw the board's outline first, with O".to_owned(), false);
        }
        let (a, b) = (edge.min, edge.max);
        s.corners = vec![a, pt(b.x, a.y), b, pt(a.x, b.y)];
        self.finish_sketch();
    }

    pub(crate) fn finish_board_words(&mut self) {
        let Some(d) = &mut self.drawing else { return };
        let (Some(words), Some(s)) = (d.words.take(), &d.sketch) else { return };
        let (item, layer) = (text_item(&words, s.layer), s.layer);
        let items = if item.is_empty() { Vec::new() } else { vec![item] };
        self.put_sketch(Tool::BoardText, layer, "", &items, &[]);
    }

    pub(crate) fn put_sketch(
        &mut self,
        tool: Tool,
        layer: Layer,
        net: &str,
        items: &[String],
        raised: &[(NodeId, u32)],
    ) {
        self.drop_begun();
        if items.is_empty() {
            return;
        }
        // One does not draw two of these in a row. An area can be changed at once.
        let once = matches!(tool, Tool::Outline | Tool::Zone);
        if once {
            self.drop_tool();
        }
        self.change(tool.label(), |e| {
            let mut new: Vec<NodeId> = Vec::new();
            for &(zone, priority) in raised {
                let text = priority.to_string();
                e.change(zone, |doc| set_value(doc, zone, "priority", &text))??;
            }
            for item in items {
                let node = e.add(item)?;
                // The file may have a name of its own for the layer.
                e.set_layer(node, layer)?;
                if tool == Tool::Zone {
                    e.set_net(node, net)?;
                }
                new.push(node);
            }
            Ok(Some(if once { new } else { Vec::new() }))
        });
    }

    /// Gives `false` for keys that mean nothing here.
    pub(crate) fn sketch_key(&mut self, key: Key) -> bool {
        let tool = self.drawing.as_ref().map(|d| d.tool);
        let Some(s) = self.sketch_mut() else { return false };
        match key {
            Key::Enter if !s.is_busy() && tool == Some(Tool::Zone) => self.cover_board(),
            Key::Enter if !s.is_busy() && tool == Some(Tool::Outline) => self.take_shape(),
            Key::Tab if tool == Some(Tool::Outline) => self.type_size(0),
            Key::Escape if s.is_busy() => self.drop_begun(),
            Key::Escape => drop(self.drop_tool()),
            Key::Enter if s.is_busy() => self.finish_sketch(),
            Key::Backspace | Key::Delete if s.is_busy() => {
                s.corners.pop();
                if !s.is_busy() {
                    self.drop_begun();
                }
                self.try_sketch();
            }
            _ => return false,
        }
        true
    }

    /// Marks where the next corner goes.
    pub(crate) fn sketch_mark(&mut self) {
        let Some(s) = self.sketch().filter(|_| !self.asks_for_words()) else { return };
        let Some(at) = s.at else { return };
        let k = self.ui.scale as f64;
        let [x, y] = self.camera.to_screen([at.x as f64, at.y as f64]);
        let r = if s.caught { 6.0 } else { 2.5 };
        let fill = if s.caught { self.ui.light.fade(0.18) } else { self.ui.light };
        let place = Area::new((x / k) as f32 - r, (y / k) as f32 - r, 2.0 * r, 2.0 * r);
        self.ui.frame(place, r, fill, self.ui.light);
    }

    pub(crate) fn sketch_note(&self) -> Option<String> {
        let d = self.drawing.as_ref()?;
        let (s, doc) = (d.sketch.as_ref()?, self.doc.as_ref()?);
        let layer = doc.layer_name(s.layer);
        if !s.is_busy()
            && let Some(words) = self.plan_words()
        {
            return Some(words);
        }
        let size = s.size(d.tool, self.unit).map_or(String::new(), |s| s + "   ");
        let what = match (d.tool, s.is_busy() || d.words.is_some()) {
            (Tool::Line, false) => "Line   Click where it starts",
            (Tool::Line, true) => "Click for a corner, double click ends, Shift keeps it straight",
            (Tool::Arc, false) => "Arc   Click where it starts",
            (Tool::Arc, true) if s.corners.len() == 1 => "Click where it ends",
            (Tool::Arc, true) => "Click where it goes through",
            (Tool::Rectangle, false) => "Rectangle   Click on a corner",
            (Tool::Circle, false) => "Circle   Click on the middle",
            (Tool::Circle, true) => "Click on its edge",
            (Tool::Polygon, false) => "Filled shape   Click on the first corner",
            (Tool::Polygon | Tool::Zone, true) => "Click for a corner, double click ends",
            (Tool::Outline, false) => "Board edge   Type its size, or pull it open",
            (Tool::Rectangle | Tool::Outline, true) => {
                "Click on the corner across, Shift for a square"
            }
            (Tool::BoardText, false) => "Text   Click where it goes",
            (Tool::BoardText, true) => "Enter puts the text down, Shift Enter starts a new line",
            (Tool::Zone, false) => {
                "Copper area   Pull it open or click its corners, Enter covers the whole board"
            }
            _ => return None,
        };
        let net = match d.tool {
            Tool::Zone if s.net.is_empty() => " for no net".to_owned(),
            Tool::Zone => format!(" for {}", ecad_schematic::unescape(&s.net)),
            _ => String::new(),
        };
        Some(format!("{size}{what}   On {layer}{net}"))
    }
}

/// The nearest place that lies straight or at half a right angle from the last corner. For a
/// rectangle, the one that makes it a square.
fn straight(from: Pt, to: Pt, tool: Tool) -> Pt {
    let (dx, dy) = (to.x as i64 - from.x as i64, to.y as i64 - from.y as i64);
    let (w, h) = (dx.abs(), dy.abs());
    let long = w.max(h);
    let along = |d: i64| (if d < 0 { -long } else { long }) as i32;
    let square = matches!(tool, Tool::Rectangle | Tool::Outline);
    if square || 2 * w.min(h) > long {
        from + pt(along(dx), along(dy))
    } else if w > h {
        pt(to.x, from.y)
    } else {
        pt(from.x, to.y)
    }
}

/// Whether a point lies in a shape with these corners, or on its edge.
fn encloses(corners: &[Pt], p: Pt) -> bool {
    let mut inside = false;
    for (i, &b) in corners.iter().enumerate() {
        let a = corners[(i + corners.len() - 1) % corners.len()];
        let cross = (b.x as i128 - a.x as i128) * (p.y as i128 - a.y as i128)
            - (b.y as i128 - a.y as i128) * (p.x as i128 - a.x as i128);
        if cross == 0 && Rect::of([a, b]).contains(p) {
            return true;
        }
        if (a.y > p.y) != (b.y > p.y) && (cross > 0) == (b.y > a.y) {
            inside = !inside;
        }
    }
    inside
}

/// An area goes before those that it lies in or across, and after those that lie in it, or the
/// smaller ones would get no copper. Gives its priority, and new ones for those within it.
fn priorities(doc: &Document, corners: &[Pt], layer: Layer) -> (u32, Vec<(NodeId, u32)>) {
    let area = Rect::of(corners.iter().copied());
    let edge = |z: &Zone| z.outline.first().map_or(Rect::EMPTY, |c| c.bounds());
    let met = doc.board.zones.iter().filter(|z| {
        let is_copper = z.keepout.is_none() && z.teardrop.is_none();
        is_copper && z.layers.contains(layer) && edge(z).touches(&area)
    });
    let is_within = |z: &&Zone| {
        z.outline.first().is_some_and(|c| c.points().iter().all(|p| encloses(corners, *p)))
    };
    let (within, others): (Vec<&Zone>, Vec<&Zone>) = met.partition(is_within);
    let own = others.iter().map(|z| z.priority + 1).max().unwrap_or(0);
    // Those within keep their order.
    let lowest = within.iter().map(|z| z.priority).min().unwrap_or(0);
    let up = (own + 1).saturating_sub(lowest);
    let raised = within.iter().filter(|_| up > 0).map(|z| (z.node, z.priority + up));
    (own, raised.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_keeps_lines_straight() {
        let from = pt(10, 10);
        assert_eq!(straight(from, pt(110, 30), Tool::Line), pt(110, 10));
        assert_eq!(straight(from, pt(20, -90), Tool::Line), pt(10, -90));
        assert_eq!(straight(from, pt(110, -70), Tool::Line), pt(110, -90));
        assert_eq!(straight(from, pt(110, 30), Tool::Rectangle), pt(110, 110));
    }

    #[test]
    fn shapes_enclose_their_edge() {
        let l = [pt(0, 0), pt(10, 0), pt(10, 10), pt(5, 10), pt(5, 5), pt(0, 5)];
        for (x, y, yes) in [(1, 1, true), (7, 9, true), (2, 7, false), (5, 7, true), (11, 5, false)]
        {
            assert_eq!(encloses(&l, pt(x, y)), yes, "{x} {y}");
        }
        assert!(l.iter().all(|p| encloses(&l, *p)));
    }

    #[test]
    fn ground_has_many_names() {
        for (net, yes) in [("GND", true), ("/power/AGND", true), ("VSS", true), ("VSSA_EN", false)]
        {
            assert_eq!(is_ground(net), yes, "{net}");
        }
        assert!(!is_ground("/ground/OUT") && !is_ground(""));
    }
}
