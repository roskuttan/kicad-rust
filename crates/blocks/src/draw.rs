//! The box of a block with its pins, and the labels at both ends.

use crate::cut::STEP;
use ecad_edit::new_id;
use ecad_edit::values::quoted;
use ecad_geom::{Nm, Pt, Rect, format_mm, pt};
use ecad_helper::room::{Room, Shape as Drawing};
use ecad_schematic::{Design, Shape};
use std::fmt::Write;

/// How wide a text is, about. Letters are 1.27 mm high.
pub fn width(text: &str) -> Nm {
    text.chars().count() as Nm * 1_150_000 + 500_000
}

fn mm(p: Pt) -> String {
    format!("{} {}", format_mm(p.x), format_mm(p.y))
}

pub fn shape_word(shape: Shape) -> &'static str {
    match shape {
        Shape::Input => "input",
        Shape::Output => "output",
        Shape::Bidirectional => "bidirectional",
        Shape::TriState => "tri_state",
        Shape::Passive => "passive",
    }
}

/// A label whose words lead away in the direction `out`. A plain one without a shape.
pub fn label(head: &str, name: &str, shape: Option<Shape>, at: Pt, out: Pt) -> String {
    let (angle, side) = match (out.x, out.y) {
        (-1, _) => (180, "right"),
        (_, -1) => (90, "left"),
        (_, 1) => (270, "right"),
        _ => (0, "left"),
    };
    let kind = shape.map_or(String::new(), |s| format!(" (shape {})", shape_word(s)));
    let bottom = if shape.is_none() { " bottom" } else { "" };
    format!(
        "({head} {}{kind} (at {} {angle}) (effects (font (size 1.27 1.27)) (justify {side}{bottom})))",
        quoted(name),
        mm(at)
    )
}

/// The room that the words of a label take.
pub fn label_box(name: &str, framed: bool, at: Pt, out: Pt) -> Rect {
    let long = width(name) + if framed { 2 * STEP } else { 0 };
    let side = pt(out.y.abs() * STEP, out.x.abs() * STEP);
    let start = at + pt(out.x * STEP / 8, out.y * STEP / 8);
    let end = at + pt(out.x * long, out.y * long);
    // Words of plain labels stand on their wire, those of others are around it.
    if framed { Rect::of([start - side, end + side]) } else { Rect::of([start - side, end]) }
}

/// A net at the edge of the box.
#[derive(Clone, Debug)]
pub struct Port {
    pub name: String,
    pub shape: Shape,
    /// Where a wire already leads to the box, and from which side: away from the box.
    pub wire: Option<(Pt, Pt)>,
    /// Whether the net needs its name beside the box. Always, if there is no wire.
    pub label: bool,
}

#[derive(Clone, Debug)]
pub struct Pin {
    pub name: String,
    pub shape: Shape,
    pub at: Pt,
    /// Away from the box.
    pub out: Pt,
}

/// The box as it will be drawn.
#[derive(Clone, Debug, Default)]
pub struct Layout {
    pub at: Pt,
    pub size: Pt,
    pub pins: Vec<Pin>,
    pub wires: Vec<[Pt; 2]>,
    /// Name, place and direction.
    pub labels: Vec<(String, Pt, Pt)>,
    /// Whether the wires that were cut lead right to it.
    pub in_place: bool,
}

const LEFT: Pt = Pt { x: -1, y: 0 };
const RIGHT: Pt = Pt { x: 1, y: 0 };
/// How far labels are from the box.
const STUB: Nm = 2 * STEP;

/// The side of each: where its wire is, or else outputs on the right and all others on the left,
/// unless those are far too many.
fn sides(ports: &[Port]) -> Vec<Pt> {
    let usual = |p: &Port| if p.shape == Shape::Output { RIGHT } else { LEFT };
    let mut all: Vec<Pt> = ports.iter().map(|p| p.wire.map_or(usual(p), |w| w.1)).collect();
    let count = |all: &[Pt], side: Pt| all.iter().filter(|s| **s == side).count();
    for i in (0..all.len()).rev() {
        let left = count(&all, LEFT);
        if left > 8 && left > count(&all, RIGHT) + 1 && all[i] == LEFT && ports[i].wire.is_none() {
            all[i] = RIGHT;
        }
    }
    all
}

/// How wide the box must be for its name and those of its pins.
fn least_width(title: &str, file: &str, ports: &[Port], sides: &[Pt]) -> Nm {
    let longest = |s: Pt| {
        let own = ports.iter().zip(sides).filter(|(_, o)| **o == s);
        let own = own.map(|(p, _)| width(&p.name) + STEP);
        own.max().unwrap_or(0)
    };
    let words = width(title).max(width("File: ") + width(file));
    let wide = (longest(LEFT) + longest(RIGHT) + 2 * STEP).max(words).max(12 * STEP);
    (wide + 2 * STEP - 1) / (2 * STEP) * 2 * STEP
}

impl Layout {
    fn drawing(&self, title: &str, file: &str, anchors: Vec<Pt>) -> Drawing {
        let corner = self.at + self.size;
        let above =
            Rect { min: self.at - pt(0, 2 * STEP), max: pt(self.at.x + width(title), self.at.y) };
        let below = Rect {
            min: pt(self.at.x, corner.y),
            max: pt(self.at.x + width("File: ") + width(file), corner.y + 2 * STEP),
        };
        let mut boxes = vec![Rect { min: self.at, max: corner }, above, below];
        boxes.extend(self.labels.iter().map(|(name, at, out)| label_box(name, false, *at, *out)));
        // The end at the box touches it, which is no fault.
        let lines = self.wires.clone();
        Drawing { boxes, lines, anchors }
    }

    /// Beside others or in the way of nothing, with all nets by name.
    fn free(title: &str, file: &str, ports: &[Port]) -> Layout {
        let mut layout = Layout::default();
        let sides = sides(ports);
        let wide = least_width(title, file, ports, &sides);
        let mut rows = [0, 0];
        for (p, &out) in ports.iter().zip(&sides) {
            let row = &mut rows[usize::from(out == RIGHT)];
            *row += 1;
            let x = if out == RIGHT { wide } else { 0 };
            layout.add(p, pt(x, *row * 2 * STEP), out);
        }
        layout.size = pt(wide, (rows[0].max(rows[1]) + 1).max(4) * 2 * STEP);
        layout
    }

    fn add(&mut self, p: &Port, at: Pt, out: Pt) {
        self.pins.push(Pin { name: p.name.clone(), shape: p.shape, at, out });
        if p.wire.is_none() {
            let end = at + pt(out.x * STUB, out.y * STUB);
            self.wires.push([at, end]);
            self.labels.push((p.name.clone(), end, out));
        }
    }

    fn shift(&mut self, by: Pt) {
        self.at += by;
        self.pins.iter_mut().for_each(|p| p.at += by);
        self.wires.iter_mut().flatten().for_each(|p| *p += by);
        self.labels.iter_mut().for_each(|l| l.1 += by);
    }

    /// In the area that was left free, right where the wires end.
    fn in_place(
        design: &Design,
        sheet: usize,
        room: &Room,
        area: Rect,
        (title, file): (&str, &str),
        ports: &[Port],
    ) -> Option<Layout> {
        let sides = sides(ports);
        let wires = || ports.iter().filter_map(|p| p.wire.map(|w| (p, w.0, w.1)));
        wires().next()?;
        let wide = least_width(title, file, ports, &sides);
        let rows: Vec<Nm> = wires().filter(|w| w.2.y == 0).map(|w| w.1.y).collect();
        let columns: Vec<Nm> = wires().filter(|w| w.2.x == 0).map(|w| w.1.x).collect();
        let middle = pt((area.min.x + area.max.x) / 2, (area.min.y + area.max.y) / 2);
        let middle = pt(middle.x / STEP * STEP, middle.y / STEP * STEP);
        let first = rows.iter().min().map_or(middle.y - 4 * STEP, |y| y - 2 * STEP);
        let last = rows.iter().max().copied().unwrap_or(first);
        // Nets without a wire go where a row is free, and below.
        let mut row_of: Vec<Option<Nm>> = vec![None; ports.len()];
        for side in [LEFT, RIGHT] {
            let taken: Vec<Nm> = wires().filter(|w| w.2 == side).map(|w| w.1.y).collect();
            let free = (1..).map(|k| first + k * 2 * STEP);
            let mut free = free.filter(|y| taken.iter().all(|t| (t - y).abs() >= 2 * STEP));
            for i in (0..ports.len()).filter(|i| ports[*i].wire.is_none() && sides[*i] == side) {
                row_of[i] = free.next();
            }
        }
        let lowest = row_of.iter().flatten().copied().max().unwrap_or(last).max(last);
        let high = (lowest - first + 2 * STEP).max(8 * STEP);
        let on_top = wires().any(|w| w.2.y < 0);
        let spread = columns.iter().min().zip(columns.iter().max());
        let wide = spread.map_or(wide, |(a, b)| wide.max(b - a + 4 * STEP));
        let start = pt(middle.x - wide / 2 / STEP * STEP, first);
        let mut tries: Vec<(Nm, Nm)> = Vec::new();
        for i in -16..=16 {
            for k in 0..=8 {
                tries.push((i, if on_top { k } else { 0 }));
            }
        }
        tries.sort_by_key(|(x, y)| x.abs() + y);
        tries.dedup();
        let page = design.page(sheet);
        for (x, y) in tries {
            // With pins at the top it may reach up a bit more, but not less far down.
            let at = start + pt(x * STEP, -y * STEP);
            let corner = pt(at.x + wide, start.y + high);
            let fits = |c: &Nm| at.x + 2 * STEP <= *c && *c <= corner.x - 2 * STEP;
            if !columns.iter().all(fits) {
                continue;
            }
            let mut layout = Layout { at, size: corner - at, in_place: true, ..Layout::default() };
            let mut ok = true;
            for (p, from, out) in wires() {
                let to = match (out.x, out.y) {
                    (-1, _) => pt(at.x, from.y),
                    (1, _) => pt(corner.x, from.y),
                    (_, -1) => pt(from.x, at.y),
                    _ => pt(from.x, corner.y),
                };
                // The wire leads towards the box, or is there already.
                let way = to - from;
                ok &= way.x * out.x <= 0 && way.y * out.y <= 0;
                layout.pins.push(Pin { name: p.name.clone(), shape: p.shape, at: to, out });
                if to != from {
                    layout.wires.push([from, to]);
                }
                if p.label {
                    layout.labels.push((p.name.clone(), to, out));
                }
            }
            if !ok {
                continue;
            }
            for ((p, out), row) in ports.iter().zip(&sides).zip(&row_of) {
                if let Some(row) = row {
                    let x = if *out == RIGHT { corner.x } else { at.x };
                    layout.add(p, pt(x, *row), *out);
                }
            }
            let anchors: Vec<Pt> = wires().map(|w| w.1).collect();
            let mut drawing = layout.drawing(title, file, anchors.clone());
            // Labels on wires that are there lie on them.
            let count = ports.iter().filter(|p| p.wire.is_some() && p.label).count();
            drawing.boxes.drain(3..3 + count);
            let hidden = page.lines.iter().any(|l| {
                let own = Rect { min: at, max: corner };
                anchors.iter().all(|a| *a != l.from && *a != l.to)
                    && own.contains(l.from)
                    && own.contains(l.to)
            });
            if !hidden && room.cost(&drawing).is_some() {
                return Some(layout);
            }
        }
        None
    }

    /// Finds a place for a box on a page. `None` if the page is full.
    pub fn find(
        design: &Design,
        sheet: usize,
        near: Rect,
        names: (&str, &str),
        ports: &[Port],
    ) -> Option<Layout> {
        let room = Room::new(design, sheet);
        if let Some(l) = Layout::in_place(design, sheet, &room, near, names, ports) {
            return Some(l);
        }
        let named: Vec<Port> = ports.iter().map(|p| Port { wire: None, ..p.clone() }).collect();
        let mut layout = Layout::free(names.0, names.1, &named);
        let all = layout.drawing(names.0, names.1, Vec::new());
        let all = all.boxes.iter().fold(Rect::EMPTY, |a, b| a.union(*b));
        let middle = pt((near.min.x + near.max.x) / 2, (near.min.y + near.max.y) / 2);
        // Everything stays on the grid if the corner that is looked for is on it.
        let min = pt(all.min.x.div_euclid(STEP) * STEP, all.min.y.div_euclid(STEP) * STEP);
        let at = room.place(all.max - min, middle, pt(0, 0))?;
        layout.shift(at - min);
        Some(layout)
    }

    /// The sheet symbol as files have it. `uses` are the project, the path of the page it is on
    /// and the page number of each use.
    pub fn text(
        &self,
        title: &str,
        file: &str,
        uuid: &str,
        uses: &[(String, String, String)],
    ) -> String {
        let mut s = format!(
            "(sheet (at {}) (size {}) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no) (fields_autoplaced yes) (stroke (width 0.1524) (type solid)) (fill (color 0 0 0 0.0000)) (uuid \"{uuid}\")",
            mm(self.at),
            mm(self.size)
        );
        let font = "(font (size 1.27 1.27))";
        let above = self.at - pt(0, 711_600);
        let below = self.at + pt(0, self.size.y + 584_600);
        let _ = write!(
            s,
            "(property \"Sheetname\" {} (at {} 0) (effects {font} (justify left bottom)))",
            quoted(title),
            mm(above)
        );
        let _ = write!(
            s,
            "(property \"Sheetfile\" {} (at {} 0) (effects {font} (justify left top)))",
            quoted(file),
            mm(below)
        );
        for p in &self.pins {
            s.push_str(&pin_text(p));
        }
        if !uses.is_empty() {
            s.push_str("(instances");
            for (project, path, number) in uses {
                let _ = write!(
                    s,
                    "(project {} (path {} (page {})))",
                    quoted(project),
                    quoted(path),
                    quoted(number)
                );
            }
            s.push(')');
        }
        s.push(')');
        s
    }
}

fn pin_text(p: &Pin) -> String {
    let (angle, side) = match (p.out.x, p.out.y) {
        (-1, _) => (180, "left"),
        (1, _) => (0, "right"),
        (_, -1) => (90, "right"),
        _ => (270, "left"),
    };
    format!(
        "(pin {} {} (at {} {angle}) (uuid \"{}\") (effects (font (size 1.27 1.27)) (justify {side})))",
        quoted(&p.name),
        shape_word(p.shape),
        mm(p.at),
        new_id()
    )
}
