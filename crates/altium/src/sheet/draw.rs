//! Lines, shapes, texts and pictures, on sheets and in symbols.

use super::file::{Record, kind};
use super::look::{Fonts, Frame, STEP, nm, paint, pen, points, raw, size, solid};
use ecad_geom::{Nm, Pt, Vec2, pt};
use ecad_import::schematic::{
    Figure, HAlign, Image, Paint, Pen, Shape, Text, TextBox, TextStyle, Turn, VAlign,
};
use ecad_import::{Level, Report, picture};
use std::collections::HashMap;
use std::f64::consts::{FRAC_PI_2, TAU};

/// What can be drawn. All of it is as seen on the page.
#[derive(Clone, Debug, PartialEq)]
pub enum Thing {
    Figure(Figure),
    Text(Text),
    Box(TextBox),
    Image(Image),
}

pub struct Artist<'a> {
    pub fonts: &'a Fonts,
    pub images: &'a HashMap<String, Vec<u8>>,
    pub in_symbol: bool,
    /// Turns Altium's texts into ours, with their variables.
    pub words: &'a dyn Fn(&str) -> String,
    /// What the report calls the place, such as the name of the sheet.
    pub place: &'a str,
}

impl Artist<'_> {
    /// `None` if this kind of record is not something drawn.
    pub fn draw(&self, r: &Record, frame: &Frame, report: &mut Report) -> Option<Vec<Thing>> {
        let p = &r.props;
        let location = size(p, "LOCATION.X", "LOCATION.Y");
        let corner = size(p, "CORNER.X", "CORNER.Y");
        let pen = pen(p);
        let figure = |shape, paint| Thing::Figure(Figure { shape, pen, paint });
        let round = |all: &[(f64, f64)]| all.iter().map(|q| frame.pt(*q)).collect::<Vec<Pt>>();
        let one = |shape| Some(vec![figure(shape, Paint::None)]);
        let filled = |shape| Some(vec![figure(shape, paint(p, self.in_symbol))]);
        match r.kind {
            kind::LINE => one(Shape::Lines(round(&[location, corner]))),
            kind::POLYLINE => {
                let all = points(p);
                let mut out = Vec::new();
                if all.len() > 1 {
                    out.push(figure(Shape::Lines(round(&all)), Paint::None));
                    line_ends(p, &all, frame, pen, &mut out);
                }
                Some(out)
            }
            kind::POLYGON => {
                let mut all = round(&points(p));
                all.extend(all.first().copied());
                if all.len() < 3 { Some(Vec::new()) } else { filled(Shape::Lines(all)) }
            }
            kind::BEZIER => {
                let all = round(&points(p));
                let mut out = Vec::new();
                let mut rest = all.as_slice();
                while rest.len() > 1 {
                    let n = if rest.len() >= 4 { 4 } else { rest.len() };
                    out.push(figure(
                        match rest[..n] {
                            [a, b, c, d] => Shape::Bezier([a, b, c, d]),
                            _ => Shape::Lines(rest[..n].to_vec()),
                        },
                        Paint::None,
                    ));
                    rest = &rest[n - 1..];
                }
                Some(out)
            }
            kind::RECTANGLE => {
                filled(Shape::Rect { a: frame.pt(location), b: frame.pt(corner), radius: 0 })
            }
            kind::ROUND_RECTANGLE => {
                let (rx, ry) = (raw(p, "CORNERXRADIUS"), raw(p, "CORNERYRADIUS"));
                let radius = nm(rx.min(ry)).max(0);
                filled(Shape::Rect { a: frame.pt(location), b: frame.pt(corner), radius })
            }
            kind::ELLIPSE => {
                let (rx, ry) = radii(p);
                let paint = paint(p, self.in_symbol);
                if rx == ry {
                    let center = frame.pt(location);
                    return Some(vec![figure(Shape::Circle { center, radius: nm(rx) }, paint)]);
                }
                if paint == Paint::None {
                    let arcs = ellipse(location, (rx, ry), 0.0, TAU);
                    let out = arcs.map(|a| figure(Shape::Bezier(a.map(|q| frame.pt(q))), paint));
                    return Some(out.collect());
                }
                let all = (0..=72).map(|i| on(location, (rx, ry), i as f64 * TAU / 72.0));
                Some(vec![figure(Shape::Lines(round(&all.collect::<Vec<_>>())), paint)])
            }
            kind::ARC | kind::ELLIPTICAL_ARC => {
                let radii = if r.kind == kind::ARC {
                    (raw(p, "RADIUS"), raw(p, "RADIUS"))
                } else {
                    radii(p)
                };
                let (from, sweep) = angles(p);
                let mut out = Vec::new();
                if radii.0 == radii.1 {
                    out.push(figure(arc(location, radii.0, from, sweep, frame), Paint::None));
                } else {
                    let arcs = ellipse(location, radii, from, sweep);
                    out.extend(
                        arcs.map(|a| figure(Shape::Bezier(a.map(|q| frame.pt(q))), Paint::None)),
                    );
                }
                Some(out)
            }
            kind::PIE => {
                let radius = raw(p, "RADIUS");
                let (from, sweep) = angles(p);
                let end = |a| on(location, (radius, radius), a);
                let paint = paint(p, self.in_symbol);
                if paint == Paint::None {
                    let sides = [end(from), location, end(from + sweep)];
                    return Some(vec![
                        figure(arc(location, radius, from, sweep, frame), Paint::None),
                        figure(Shape::Lines(round(&sides)), Paint::None),
                    ]);
                }
                let n = (sweep / TAU * 72.0).ceil().max(1.0) as i32;
                let mut all = vec![location];
                all.extend((0..=n).map(|i| end(from + sweep * i as f64 / n as f64)));
                all.push(location);
                Some(vec![figure(Shape::Lines(round(&all)), paint)])
            }
            kind::LABEL | kind::HYPERLINK => {
                let (vertical, style) = self.fonts.placed(p);
                let text = (self.words)(p.text("TEXT"));
                let at = frame.pt(location);
                let text = Text { text, at, vertical, style };
                Some(if text.text.trim().is_empty() { vec![] } else { vec![Thing::Text(text)] })
            }
            kind::TEXT_FRAME | kind::NOTE => Some(vec![Thing::Box(self.text_box(r, frame))]),
            kind::IMAGE => {
                Some(self.image(r, frame, report).map(Thing::Image).into_iter().collect())
            }
            kind::IEEE_SYMBOL => {
                let text = "Signal marks (IEEE symbols) drawn in symbols are left out";
                report.item(Level::Lost, text, self.place);
                Some(Vec::new())
            }
            _ => None,
        }
    }

    fn text_box(&self, r: &Record, frame: &Frame) -> TextBox {
        let p = &r.props;
        let a = frame.pt(size(p, "LOCATION.X", "LOCATION.Y"));
        let b = frame.pt(size(p, "CORNER.X", "CORNER.Y"));
        let mut text = p.text("TEXT").replace("~1", "\n");
        if r.kind == kind::NOTE && !p.text("AUTHOR").is_empty() {
            text = format!("{}\n{text}", p.text("AUTHOR"));
        }
        let h_align = match p.int("ALIGNMENT") {
            Some(2) => HAlign::Center,
            Some(3) => HAlign::Right,
            _ => HAlign::Left,
        };
        let color = super::look::color(p, "TEXTCOLOR");
        let style = self.fonts.style(p.int("FONTID"));
        let border = p.yes("SHOWBORDER") || r.kind == kind::NOTE;
        TextBox {
            text: (self.words)(text.trim_end()),
            at: pt(a.x.min(b.x), a.y.min(b.y)),
            size: pt((a.x - b.x).abs(), (a.y - b.y).abs()),
            vertical: false,
            margin: nm(raw(p, "TEXTMARGIN")).max(0),
            style: TextStyle { color, h_align, v_align: VAlign::Top, ..style },
            pen: if border { pen(p) } else { Pen { width: -1, ..Pen::default() } },
            fill: p.yes("ISSOLID").then(|| solid(p)),
        }
    }

    fn image(&self, r: &Record, frame: &Frame, report: &mut Report) -> Option<Image> {
        let p = &r.props;
        let name = p.text("FILENAME");
        let short = crate::names::file_of(name);
        let Some(data) = self.images.get(name) else {
            let text = "Pictures that are only linked, not part of the file, are missing";
            report.item(Level::Lost, text, short);
            return None;
        };
        let Some((data, natural)) = picture(data) else {
            let text = "Pictures in a format we cannot show are missing";
            report.item(Level::Lost, text, short);
            return None;
        };
        let a = frame.pt(size(p, "LOCATION.X", "LOCATION.Y"));
        let b = frame.pt(size(p, "CORNER.X", "CORNER.Y"));
        let there = Vec2::new((a.x - b.x).abs() as f64, (a.y - b.y).abs() as f64);
        let scale = (there.x / natural.x).min(there.y / natural.y);
        (scale > 0.0).then(|| Image { at: middle(a, b), scale, data })
    }
}

pub fn middle(a: Pt, b: Pt) -> Pt {
    let half = |a: Nm, b: Nm| ((a as i64 + b as i64) / 2 / 100 * 100) as Nm;
    pt(half(a.x, b.x), half(a.y, b.y))
}

fn radii(p: &crate::props::Props) -> (f64, f64) {
    let rx = raw(p, "RADIUS");
    (rx, if p.has("SECONDARYRADIUS") { raw(p, "SECONDARYRADIUS") } else { rx })
}

/// Where an arc starts and how far it goes, against the clock.
fn angles(p: &crate::props::Props) -> (f64, f64) {
    let angle = |key| p.number(key).unwrap_or(0.0);
    let (from, to) = (angle("STARTANGLE"), angle("ENDANGLE"));
    let sweep = (to - from).rem_euclid(360.0);
    let sweep = if sweep < 1e-6 { 360.0 } else { sweep };
    (from.to_radians(), sweep.to_radians())
}

fn on(center: (f64, f64), radii: (f64, f64), angle: f64) -> (f64, f64) {
    (center.0 + radii.0 * angle.cos(), center.1 + radii.1 * angle.sin())
}

fn arc(center: (f64, f64), radius: f64, from: f64, sweep: f64, frame: &Frame) -> Shape {
    let at = |a| frame.pt(on(center, (radius, radius), a));
    let (start, mid, end) = (at(from), at(from + sweep / 2.0), at(from + sweep));
    if start == end || sweep > TAU - 1e-6 {
        return Shape::Circle { center: frame.pt(center), radius: nm(radius) };
    }
    Shape::Arc { start, mid, end }
}

/// A part of an ellipse as curves of at most a quarter each.
fn ellipse(
    center: (f64, f64),
    radii: (f64, f64),
    from: f64,
    sweep: f64,
) -> impl Iterator<Item = [(f64, f64); 4]> {
    let n = (sweep / FRAC_PI_2 - 1e-9).ceil().max(1.0);
    let step = sweep / n;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    (0..n as i32).map(move |i| {
        let (a, b) = (from + step * i as f64, from + step * (i + 1) as f64);
        let (p, q) = (on(center, radii, a), on(center, radii, b));
        let slope = |a: f64| (-radii.0 * a.sin() * k, radii.1 * a.cos() * k);
        let (s, t) = (slope(a), slope(b));
        [p, (p.0 + s.0, p.1 + s.1), (q.0 - t.0, q.1 - t.1), q]
    })
}

/// Arrows and other ends of lines.
fn line_ends(
    p: &crate::props::Props,
    all: &[(f64, f64)],
    frame: &Frame,
    pen: Pen,
    out: &mut Vec<Thing>,
) {
    let size = (p.int("LINESHAPESIZE").unwrap_or(0).clamp(0, 5) as f64 + 1.0) * 2.0 * STEP;
    let ends = [
        ("STARTLINESHAPE", all[0], all[1]),
        ("ENDLINESHAPE", all[all.len() - 1], all[all.len() - 2]),
    ];
    for (key, tip, before) in ends {
        let (dx, dy) = (before.0 - tip.0, before.1 - tip.1);
        let length = dx.hypot(dy);
        let shape = p.int(key).unwrap_or(0);
        if length == 0.0 || shape == 0 {
            continue;
        }
        let (ux, uy) = (dx / length * size, dy / length * size);
        // `along` the line from its end and `across` it, in sizes.
        let at = |along: f64, across: f64| {
            let across = across / 2.0;
            frame.pt((tip.0 + ux * along - uy * across, tip.1 + uy * along + ux * across))
        };
        let lines = |all: Vec<Pt>| Shape::Lines(all);
        let (shape, paint) = match shape {
            1 => (lines(vec![at(1.0, 1.0), at(0.0, 0.0), at(1.0, -1.0)]), Paint::None),
            2 => {
                let tip = at(0.0, 0.0);
                (lines(vec![tip, at(1.0, 1.0), at(1.0, -1.0), tip]), Paint::Outline)
            }
            3 => (lines(vec![at(-1.0, 1.0), at(0.0, 0.0), at(-1.0, -1.0)]), Paint::None),
            4 => {
                let (a, b) = (at(0.0, 0.0), at(-1.0, 1.0));
                (lines(vec![a, b, at(-0.5, 0.0), at(-1.0, -1.0), a]), Paint::Outline)
            }
            5 => (Shape::Circle { center: at(0.0, 0.0), radius: nm(size / 2.0) }, Paint::Outline),
            _ => {
                let a = at(-0.5, 1.0);
                (lines(vec![a, at(0.5, 1.0), at(0.5, -1.0), at(-0.5, -1.0), a]), Paint::Outline)
            }
        };
        out.push(Thing::Figure(Figure {
            shape,
            pen: Pen { style: Default::default(), ..pen },
            paint,
        }));
    }
}

/// Takes a thing from the page into the frame of a symbol that stands at `at`.
pub fn into_symbol(thing: Thing, at: Pt, turn: Turn) -> Thing {
    let back = turn.back();
    let place = |p: Pt| back.apply(p - at);
    match thing {
        Thing::Figure(mut f) => {
            f.shape.map(place);
            Thing::Figure(f)
        }
        Thing::Text(t) => {
            let (vertical, style) = t.style.before_in_symbol(turn, t.vertical);
            Thing::Text(Text { at: place(t.at), vertical, style, ..t })
        }
        Thing::Box(b) => {
            let (vertical, style) = b.style.before_in_symbol(turn, b.vertical);
            let (p, q) = (place(b.at), place(b.at + b.size));
            let at = pt(p.x.min(q.x), p.y.min(q.y));
            let size = pt((p.x - q.x).abs(), (p.y - q.y).abs());
            Thing::Box(TextBox { at, size, vertical, style, ..b })
        }
        Thing::Image(i) => Thing::Image(i),
    }
}
