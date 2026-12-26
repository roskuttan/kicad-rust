//! Dimensions, which are drawings with places to measure from, arrows and a text.

use super::draw::{self, length, place};
use super::layers::What;
use super::Converter;
use crate::design::{Item, Piece, PieceKind, Shape, Unit};
use ecad_geom::{Pt, Vec2};
use ecad_import::board::*;
use ecad_import::dimension_format;

/// Places nearer than this are the same.
const NEAR: f64 = 3_000.0;

fn corners(p: &Piece) -> Vec<Pt> {
    match &p.shape {
        Shape::Path { corners, .. } => corners.iter().map(|c| place(c.at)).collect(),
        Shape::Circle { .. } => Vec::new(),
    }
}

impl Converter<'_> {
    /// Takes over a drawing that is a dimension between two places. `false` if it is another one.
    pub fn dimension(&mut self, item: &Item) -> bool {
        let of = |kind: PieceKind| -> Vec<Vec<Pt>> {
            item.pieces.iter().filter(|p| p.kind == kind).map(corners).collect()
        };
        let (bases, arrows) = (of(PieceKind::Base), of(PieceKind::Arrow));
        let ([a, b], [one, two]) = (&bases[..], &arrows[..]) else { return false };
        let ([start, ..], [end, ..]) = (&a[..], &b[..]) else { return false };
        let ([tip, tail, ..], [far, ..]) = (&one[..], &two[..]) else { return false };
        let (start, end, tip, far) = (*start, *end, *tip, *far);
        let way = (far - tip).vec();
        let long = way.length();
        if long < NEAR {
            return false;
        }
        let along = way.scaled(1.0 / long);
        let across = Vec2::new(-along.y, along.x);
        // The arrows have to stand over the places that are measured.
        let off = |p: Pt, q: Pt| (p - q).vec().dot(along).abs();
        if off(tip, start) > NEAR || off(far, end) > NEAR {
            return false;
        }
        let [first, others @ ..] = &item.texts[..] else { return false };
        let n = item.pieces.first().map_or(first.layer, |p| p.layer);
        let layer = self.layer(n, What::Lines);
        let Some(mut text) = draw::text(first, layer) else { return false };
        let units = match self.design.unit {
            Unit::Mm => [Units::Mm, Units::Mils, Units::Inch],
            Unit::Mil => [Units::Mils, Units::Inch, Units::Mm],
            Unit::Inch => [Units::Inch, Units::Mils, Units::Mm],
        };
        let format = dimension_format(&text.text, long, &units);
        let format = format.unwrap_or_else(|| DimensionFormat {
            prefix: String::new(),
            suffix: String::new(),
            units: units[0],
            units_style: UnitsStyle::None,
            precision: 2,
            instead: Some(text.text.clone()),
            trim_zeroes: false,
        });
        text.layer = layer;
        let height = (tip - start).vec().dot(across);
        let straight = |v: f64| (v * long).abs() <= NEAR;
        let (kind, end) = if straight(along.y) {
            let height = (tip - start).y;
            (DimensionKind::Orthogonal { height, vertical: false }, end)
        } else if straight(along.x) {
            let height = (tip - start).x;
            (DimensionKind::Orthogonal { height, vertical: true }, end)
        } else {
            let end = start + along.scaled(long).round();
            (DimensionKind::Aligned { height: height.round() as ecad_geom::Nm }, end)
        };
        let heads = of(PieceKind::ArrowHead);
        let head = heads.iter().flatten().map(|p| (*p - tip).vec().dot(along).abs());
        let head = head.filter(|l| *l < long / 2.0).fold(0.0, f64::max);
        // How far the lines from the places stay away from them, and how far they go on.
        let (mut away, mut over) = (f64::MAX, 0.0_f64);
        for (l, from) in of(PieceKind::Extension).iter().zip([start, end]) {
            for p in l {
                let up = (tip - from).vec().dot(across).signum();
                away = away.min((*p - from).vec().dot(across) * up);
                over = over.max((*p - tip).vec().dot(across) * up);
            }
        }
        let width = item.pieces.iter().filter(|p| p.kind == PieceKind::Arrow);
        let width = width.map(|p| length(p.width)).max().unwrap_or(0);
        self.board.dimensions.push(Dimension {
            kind,
            start,
            end,
            layer,
            text,
            text_place: TextPlace::Manual,
            text_aligned: false,
            format,
            line_width: if width >= 1_000 { width } else { draw::usual_width(layer) },
            arrow_length: if head > 1_000.0 { head.round() as ecad_geom::Nm } else { 1_270_000 },
            inward: (*tail - tip).vec().dot(along) < 0.0,
            extension_offset: if away < f64::MAX { length(away.max(0.0)) } else { 0 },
            extension_height: length(over.max(0.0)),
            locked: false,
            group: None,
        });
        others.iter().for_each(|t| self.board_text(t));
        true
    }
}
