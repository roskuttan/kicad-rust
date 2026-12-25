//! Draws where the holes of a board are, with a mark for each tool and a table of the tools.

use crate::page::{Line, put_text};
use crate::sink::{Memory, Sink};
use crate::{Bar, Ink, Item, Scene, Sheet, Source, Surface, Vertex, Word};
use ecad_board::{HAlign, Layer, LayerSet, NetId, VAlign};
use ecad_geom::{Nm, Pt, Rect, Vec2};
use std::f64::consts::PI;

/// A row of the table, and the holes that get its mark.
#[derive(Clone, Debug)]
pub struct DrillRow {
    /// What stands beside the mark.
    pub cells: Vec<String>,
    pub diameter: Nm,
    /// Where the middle of the tool starts and stops. Both are the same for a round hole.
    pub holes: Vec<(Pt, Pt)>,
}

/// The marks are drawn with this.
pub const MARKS: Surface = Surface::Ink(Ink::Pin, None);
/// The table and its texts are drawn with this.
pub const TABLE: Surface = Surface::Ink(Ink::Frame, None);

const ROUND: u8 = 0o100;
const SQUARE: u8 = 0o40;
const DIAMOND: u8 = 0o20;
/// The marks of KiCad in its order: bits for circle, square, diamond, `-`, `|`, `\` and `/`.
#[rustfmt::skip]
const PATTERNS: [u8; 59] = [
    0o003, 0o100, 0o014, 0o040, 0o020,
    0o103, 0o017, 0o043, 0o023, 0o114, 0o140, 0o120, 0o054, 0o034, 0o060,
    0o117, 0o143, 0o123, 0o057, 0o037, 0o063, 0o154, 0o134, 0o074,
    0o174, 0o163, 0o157, 0o137, 0o077, 0o177,
    0o110, 0o104, 0o101, 0o050, 0o044, 0o041, 0o030, 0o024, 0o021, 0o150, 0o144, 0o141,
    0o130, 0o124, 0o121, 0o070, 0o064, 0o061, 0o170, 0o164, 0o161,
    0o102, 0o042, 0o022, 0o142, 0o122, 0o062, 0o162, 0o177,
];

/// Sizes on paper, in millimetres.
const LETTER: f64 = 2.2;
const ROW: f64 = 5.0;
const PAD: f64 = 2.0;
const GAP: f64 = 8.0;
const PEN: f64 = 0.15;
const MARK_IN_TABLE: f64 = 3.0;

/// The edge of the board as in `board`, a mark on each hole, and below it a table with `head` over
/// its columns. `scale` is that of the paper, so that the table can be read at any.
pub fn build_drill_map(
    board: &Scene,
    title: &str,
    head: &[&str],
    rows: &[DrillRow],
    scale: f64,
) -> (Scene, Vec<Word>) {
    let mm = |v: f64| ecad_geom::round(v * 1e6 / scale);
    let edge = board.sheet(Surface::Layer(Layer::EDGE));
    let mut area = edge.map_or(Rect::EMPTY, area_of);
    let mut sink = Sink::new();
    for (i, row) in rows.iter().enumerate() {
        sink.begin(Source::Frame(i as u32), NetId(0));
        for &(a, b) in &row.holes {
            area.add(a);
            area.add(b);
            let middle = Vec2::new(
                (f64::from(a.x) + f64::from(b.x)) / 2.0,
                (f64::from(a.y) + f64::from(b.y)) / 2.0,
            );
            mark(&mut sink, i, middle, f64::from(row.diameter), f64::from(mm(PEN)) / 2.0);
            if a != b {
                slot(&mut sink, a.vec(), b.vec(), f64::from(row.diameter), mm(PEN / 2.0));
            }
        }
    }
    if area == Rect::EMPTY {
        area = Rect::of([Pt::default()]);
    }

    sink.begin(Source::Frame(rows.len() as u32), NetId(0));
    let size = Pt { x: mm(LETTER), y: mm(LETTER) };
    let width = |text: &str| {
        let at = Pt::default();
        ecad_text::bounds(text, at, &crate::page::style(&line(text, at, size))).size().0 as Nm
    };
    // The first column has the marks.
    let mut columns = vec![area.min.x, area.min.x + width("Mark") + 2 * mm(PAD)];
    for (i, name) in head.iter().enumerate() {
        let cells = rows.iter().filter_map(|r| r.cells.get(i)).map(|c| width(c));
        let widest = cells.fold(width(name), Nm::max);
        columns.push(columns[i + 1] + widest + 2 * mm(PAD));
    }
    let (left, right) = (columns[0], columns[columns.len() - 1]);
    let top = area.max.y + mm(GAP + ROW);
    let middle = |row: usize| top + mm(ROW * (row as f64 + 0.5));
    let mut words = Vec::new();
    let mut put = |sink: &mut Sink, text: &str, x: Nm, y: Nm| {
        put_text(sink, Some(&mut words), TABLE, &line(text, Pt { x, y }, size), 0);
    };
    put(&mut sink, title, left, top - mm(ROW * 0.7));
    put(&mut sink, "Mark", left + mm(PAD), middle(0));
    for (i, name) in head.iter().enumerate() {
        put(&mut sink, name, columns[i + 1] + mm(PAD), middle(0));
    }
    for (n, row) in rows.iter().enumerate() {
        let y = middle(n + 1);
        let at = Vec2::new((f64::from(left) + f64::from(columns[1])) / 2.0, f64::from(y));
        mark(&mut sink, n, at, f64::from(mm(MARK_IN_TABLE)), f64::from(mm(PEN)));
        for (cell, x) in row.cells.iter().zip(&columns[1..]) {
            put(&mut sink, cell, x + mm(PAD), y);
        }
    }
    let bottom = top + mm(ROW * (rows.len() + 1) as f64);
    for n in 0..=rows.len() + 1 {
        let y = top + mm(ROW * n as f64);
        sink.polyline(TABLE, [Pt { x: left, y }, Pt { x: right, y }], mm(PEN));
    }
    for x in columns {
        sink.polyline(TABLE, [Pt { x, y: top }, Pt { x, y: bottom }], mm(PEN));
    }

    let mut scene = Sink::finish(vec![sink], LayerSet::EMPTY, &mut Memory::default());
    if let Some(edge) = edge {
        let item = scene.items.len() as u32;
        scene.items.push(Item { source: Source::Frame(item), net: NetId(0) });
        scene.sheets.push(Sheet {
            surface: edge.surface,
            bars: edge.bars.iter().map(|b| Bar { item, ..*b }).collect(),
            vertices: edge.vertices.iter().map(|v| Vertex { item, ..*v }).collect(),
            indices: edge.indices.clone(),
        });
    }
    scene.bounds = scene.bounds.union(area);
    (scene, words)
}

fn line(text: &str, at: Pt, size: Pt) -> Line<'_> {
    Line {
        text,
        at,
        angle: 0.0,
        h_align: HAlign::Left,
        v_align: VAlign::Center,
        size,
        pen: ecad_text::pen_width(size, None, false),
        italic: false,
        spacing: 1.0,
    }
}

fn area_of(sheet: &Sheet) -> Rect {
    let bars = sheet.bars.iter().fold(Rect::EMPTY, |all, b| all.union(b.bounds()));
    sheet.vertices.iter().fold(bars, |mut all, v| {
        all.add(Pt { x: v.at[0], y: v.at[1] });
        all
    })
}

/// The mark of row `i`. With more rows than marks, the last ones share theirs.
fn mark(sink: &mut Sink, i: usize, at: Vec2, size: f64, pen: f64) {
    let pattern = PATTERNS[i.min(PATTERNS.len() - 1)];
    let r = size / 2.0;
    let to = |x: f64, y: f64| at + Vec2::new(x * r, y * r);
    let mut closed = |points: &[Vec2]| {
        for (i, a) in points.iter().enumerate() {
            sink.line(MARKS, *a, points[(i + 1) % points.len()], pen);
        }
    };
    if pattern & ROUND != 0 {
        let steps = 32;
        let point = |i| {
            let (y, x) = (2.0 * PI * f64::from(i) / f64::from(steps)).sin_cos();
            to(x, y)
        };
        closed(&(0..steps).map(point).collect::<Vec<_>>());
    }
    let k = std::f64::consts::FRAC_1_SQRT_2;
    if pattern & SQUARE != 0 {
        closed(&[to(-k, -k), to(k, -k), to(k, k), to(-k, k)]);
    }
    if pattern & DIAMOND != 0 {
        closed(&[to(-1.0, 0.0), to(0.0, -1.0), to(1.0, 0.0), to(0.0, 1.0)]);
    }
    let bars = [(0o10, 1.0, 0.0), (0o4, 0.0, 1.0), (0o2, k, k), (0o1, k, -k)];
    for (_, x, y) in bars.into_iter().filter(|b| pattern & b.0 != 0) {
        sink.line(MARKS, to(-x, -y), to(x, y), pen);
    }
}

/// The outline of a long hole.
fn slot(sink: &mut Sink, a: Vec2, b: Vec2, diameter: f64, pen: Nm) {
    let start = (b.y - a.y).atan2(b.x - a.x) + PI / 2.0;
    let steps = 16;
    let half = |c: Vec2, from: f64| {
        (0..=steps).map(move |i| {
            let (y, x) = (from + PI * f64::from(i) / f64::from(steps)).sin_cos();
            (c + Vec2::new(x * diameter / 2.0, y * diameter / 2.0)).round()
        })
    };
    let points: Vec<Pt> = half(a, start).chain(half(b, start + PI)).collect();
    let first = points[0];
    sink.polyline(MARKS, points.into_iter().chain([first]), pen);
}
