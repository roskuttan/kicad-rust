//! Text cut out of a filled box.

use crate::sink::Sink;
use crate::stroke::rounded;
use crate::{Surface, TOLERANCE};
use ecad_board::{Text, TextBox};
use ecad_geom::{Pt, Rect, Vec2, circle_segments, pt, round};
use i_overlay::core::fill_rule::FillRule;
use i_overlay::core::overlay::{Overlay, ShapeType};
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::i_float::int::point::IntPoint;

pub(crate) type Ring = Vec<IntPoint<i64>>;

pub(crate) fn ring(points: impl IntoIterator<Item = Pt>) -> Ring {
    points
        .into_iter()
        .map(|p| IntPoint::new(p.x as i64, p.y as i64))
        .collect()
}

/// The letters as filled outlines. Each group is one shape with its holes.
pub(crate) fn letters(t: &Text, text: &str) -> Vec<Vec<Ring>> {
    if !t.drawn.is_empty() {
        return t
            .drawn
            .iter()
            .map(|l| l.iter().map(|c| ring(c.flat(TOLERANCE))).collect())
            .collect();
    }
    let style = crate::text::style(t);
    let pen = style.pen as f64;
    let mut out = Vec::new();
    // KiCad places cut out letters by the width in the file, not by the one it draws with.
    let place = ecad_text::Style {
        pen: t.thickness.unwrap_or(0),
        ..style
    };
    ecad_text::layout(text, t.position, &place, |stroke| {
        let ends = stroke.windows(2).map(|w| (w[0], w[1]));
        let dot = (stroke.len() == 1).then(|| (stroke[0], stroke[0]));
        out.extend(ends.chain(dot).map(|(a, b)| vec![ring(capsule(a, b, pen))]));
    });
    out
}

fn capsule(a: Vec2, b: Vec2, width: f64) -> Vec<Pt> {
    let r = width / 2.0;
    let d = b - a;
    let length = d.length();
    if length == 0.0 {
        let n = circle_segments(r, TOLERANCE);
        let at = |i| std::f64::consts::TAU * i as f64 / n as f64;
        return (0..n)
            .map(|i| (a + Vec2::new(at(i).cos(), at(i).sin()).scaled(r)).round())
            .collect();
    }
    let along = d.scaled(r / length);
    let side = Vec2::new(-along.y, along.x);
    let (a, b) = (a - along, b + along);
    // Slightly smaller than half the width, so that the straight ends do not vanish.
    let corners = [a - side, b - side, b + side, a + side].map(|p| (p, r * 0.9999));
    rounded(&corners).into_iter().map(Vec2::round).collect()
}

impl Sink {
    pub fn knockout_text(&mut self, s: Surface, t: &Text, text: &str) {
        let letters = letters(t, text);
        let angle = crate::text::drawn_angle(t);
        let back = |p: &IntPoint<i64>| (pt(p.x as i32, p.y as i32) - t.position).rotated(-angle);
        let mut area = Rect::EMPTY;
        letters
            .iter()
            .flatten()
            .flatten()
            .for_each(|p| area.add(back(p)));
        if area.is_empty() {
            return;
        }
        let pen = ecad_text::pen_width(t.size, t.thickness, t.bold) as f64;
        let r = area.grown(round(pen / 2.0).max(round(t.size.y as f64 / 9.0)));
        let corners = [r.min, pt(r.max.x, r.min.y), r.max, pt(r.min.x, r.max.y)]
            .map(|p| p.rotated(angle) + t.position);
        self.cut_out(s, corners, letters);
    }

    pub fn knockout_box(&mut self, s: Surface, b: &TextBox, text: &str) {
        self.cut_out(s, b.corners, letters(&b.text, text));
    }

    pub(crate) fn cut_out(&mut self, s: Surface, corners: [Pt; 4], letters: Vec<Vec<Ring>>) {
        let mut o = Overlay::<i64>::new(256);
        o.add_contour(&ring(corners), ShapeType::Subject);
        for letter in &letters {
            // This makes all outlines run one way and all holes the other.
            let mut one = Overlay::<i64>::new(64);
            letter
                .iter()
                .for_each(|r| one.add_contour(r, ShapeType::Subject));
            let rule = if letter.len() == 1 {
                FillRule::NonZero
            } else {
                FillRule::EvenOdd
            };
            for r in one
                .overlay(OverlayRule::Subject, rule)
                .into_iter()
                .flatten()
            {
                o.add_contour(&r, ShapeType::Clip);
            }
        }
        for shape in o.overlay(OverlayRule::Difference, FillRule::NonZero) {
            let (mut points, mut starts) = (Vec::new(), Vec::new());
            for r in shape {
                if !points.is_empty() {
                    starts.push(points.len() as u32);
                }
                points.extend(r.iter().map(|p| pt(p.x as i32, p.y as i32)));
            }
            self.polygon_with_holes(s, points, starts);
        }
    }
}
