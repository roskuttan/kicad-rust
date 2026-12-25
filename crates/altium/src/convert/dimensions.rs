use super::texts::{font_scale, scaled};
use super::{Converter, Place, angle};
use crate::props::Props;
use ecad_geom::{Geometry, HAlign, Nm, Pt, VAlign, Vec2, pt};
use ecad_import::Level;
use ecad_import::board::*;

/// What its numbers stand for.
mod kind {
    pub const LINEAR: i64 = 1;
    pub const ANGULAR: i64 = 2;
    pub const RADIAL: i64 = 3;
    pub const LEADER: i64 = 4;
    pub const DATUM: i64 = 5;
    pub const BASELINE: i64 = 6;
    pub const CENTER: i64 = 7;
    pub const LINEAR_DIAMETER: i64 = 9;
    pub const RADIAL_DIAMETER: i64 = 10;
}

fn place(p: &Props, name: &str) -> Option<Pt> {
    let (x, y) = name.split_once(',')?;
    Some(pt(p.length(x)?, -p.length(y)?))
}

/// The measured length as it is shown.
fn measured(length: f64, f: &DimensionFormat) -> String {
    let value = match f.units {
        Units::Inch => length / 25.4e6,
        Units::Mils => length / 25.4e3,
        Units::Cm => length / 1e7,
        Units::Um => length / 1e3,
        Units::Mm => length / 1e6,
    };
    format!("{value:.*}", f.precision)
}

impl Converter<'_> {
    pub fn read_dimensions(&mut self) {
        let doc = self.doc;
        for p in &doc.dimensions {
            let on =
                if p.has("DIMENSIONLAYER") { p.text("DIMENSIONLAYER") } else { p.text("LAYER") };
            let Some(layer) = self.dimension_layer(on) else { continue };
            let count =
                usize::try_from(p.int("REFERENCES_COUNT").unwrap_or(0)).unwrap_or(0).min(1000);
            let references: Vec<Pt> = (0..count)
                .filter_map(|i| place(p, &format!("REFERENCE{i}POINTX,REFERENCE{i}POINTY")))
                .collect();
            let first = place(p, "X1,Y1").unwrap_or_default();
            let what = match p.int("DIMENSIONKIND").unwrap_or(0) {
                kind::LINEAR | kind::LINEAR_DIAMETER if references.len() >= 2 => {
                    self.linear(p, layer, references[0], references[1], first);
                    continue;
                }
                kind::RADIAL if !references.is_empty() => {
                    self.radial(p, layer, references[0], first);
                    continue;
                }
                kind::RADIAL_DIAMETER if !references.is_empty() => {
                    let center = references[0];
                    let rim = self.rim(p, center, first);
                    self.linear(p, layer, center + (center - rim), rim, center + (center - rim));
                    continue;
                }
                kind::LEADER if !references.is_empty() => {
                    self.leader(p, layer, &references);
                    continue;
                }
                kind::CENTER => {
                    let arm = pt(0, -p.length("HEIGHT").unwrap_or(0) / 2);
                    let turned = angle(p.number("ANGLE").unwrap_or(0.0));
                    let mut d = self.dimension(
                        p,
                        layer,
                        DimensionKind::Center,
                        first,
                        first + arm.rotated(turned),
                    );
                    d.text.text.clear();
                    self.board.dimensions.push(d);
                    continue;
                }
                kind::ANGULAR => "angular",
                kind::DATUM => "datum",
                kind::BASELINE => "baseline",
                _ => "of an unknown kind",
            };
            self.report.item(Level::Lost, "Dimensions of kinds that KiCad does not have", what);
        }
    }

    fn dimension_layer(&mut self, name: &str) -> Option<Layer> {
        if let Some(l) = self.layers.named(name) {
            return Some(l);
        }
        if let Some(number) = crate::records::layer_number(name)
            && self.layers.place(number) == Place::Off
        {
            let text = "Drawings on mechanical layers that are switched off were left out";
            self.report.item(Level::Info, text, self.layers.name(number));
            return None;
        }
        self.report.item(Level::Lost, "Dimensions on layers the board does not have", name);
        None
    }

    /// A dimension with everything but its text's place.
    fn dimension(
        &self,
        p: &Props,
        layer: Layer,
        kind: DimensionKind,
        start: Pt,
        end: Pt,
    ) -> Dimension {
        let length = |k: &str| p.length(k).unwrap_or(0);
        let metric = self.doc.board.int("DISPLAYUNIT") != Some(1);
        let units = match p.text("TEXTDIMENSIONUNIT") {
            "Inches" => Units::Inch,
            "Mils" => Units::Mils,
            "Centimeters" => Units::Cm,
            "Millimeters" | "" => Units::Mm,
            _ if metric => Units::Mm,
            _ => Units::Mils,
        };
        let mut format = DimensionFormat {
            prefix: p.text("TEXTPREFIX").to_owned(),
            suffix: p.text("TEXTSUFFIX").to_owned(),
            units,
            units_style: UnitsStyle::None,
            precision: p.int("TEXTPRECISION").unwrap_or(2).clamp(0, 5) as usize,
            instead: None,
            trim_zeroes: false,
        };
        let size = match kind {
            DimensionKind::Orthogonal { vertical: true, .. } => (end.y - start.y).abs() as f64,
            DimensionKind::Orthogonal { .. } => (end.x - start.x).abs() as f64,
            _ => start.distance(end),
        };
        let shown = measured(size, &format);
        if units == Units::Cm {
            format.instead = Some(shown.clone());
        }
        let outline_font = p.yes("USETTFONTS");
        let font = p.text("FONTNAME");
        let height = length("TEXTHEIGHT").max(1_000);
        let height = if outline_font { scaled(height, font_scale(font)) } else { height };
        let text = Text {
            size: pt(height, height),
            thickness: (!outline_font).then_some(length("TEXTLINEWIDTH")).filter(|w| *w > 0),
            bold: p.yes("BOLD"),
            italic: p.yes("ITALIC"),
            font: (outline_font && !font.is_empty()).then(|| font.to_owned()),
            angle: angle(p.number("TEXT1ANGLE").unwrap_or(0.0)),
            mirror: p.yes("TEXT1MIRROR"),
            h_align: HAlign::Center,
            v_align: VAlign::Center,
            ..Text::new(format!("{}{shown}{}", format.prefix, format.suffix), start, layer)
        };
        Dimension {
            group: None,
            kind,
            start,
            end,
            layer,
            text,
            text_place: TextPlace::Manual,
            text_aligned: false,
            format,
            line_width: length("LINEWIDTH"),
            arrow_length: length("ARROWSIZE"),
            inward: p.text("ARROWPOSITION") == "Outside",
            extension_offset: length("EXTENSIONPICKGAP"),
            extension_height: length("EXTENSIONOFFSET"),
            locked: p.yes("DIMENSIONLOCKED"),
        }
    }

    /// The middle of a dimension's text. The file has the lower left corner of a box around it.
    fn text_middle(&self, p: &Props, d: &Dimension) -> Option<(Pt, Nm)> {
        let corner = place(p, "TEXT1X,TEXT1Y")?;
        let pen = p.length("TEXTLINEWIDTH").unwrap_or(0);
        let wide = ecad_text::advance(&d.text.text, d.text.size) + 2 * pen;
        let high = p.length("TEXTHEIGHT").unwrap_or(0) + 2 * pen;
        let side = if d.text.mirror { -wide } else { wide };
        Some((corner + pt(side / 2, -high / 2).rotated(d.text.angle), wide))
    }

    /// `at` is the end of the line with the arrows that belongs to `a`.
    fn linear(&mut self, p: &Props, layer: Layer, a: Pt, b: Pt, at: Pt) {
        let across = (at - a).vec();
        let turned = p.number("ANGLE").unwrap_or_else(|| {
            let along =
                if across.length() > 0.0 { Vec2::new(across.y, -across.x) } else { (b - a).vec() };
            (-along.y).atan2(along.x).to_degrees()
        });
        let turned = angle(turned);
        let (kind, end, line) = match turned.0 % 180.0 {
            t if t.min(180.0 - t) < 0.01 => {
                let height = at.y - a.y;
                (
                    DimensionKind::Orthogonal { height, vertical: false },
                    b,
                    [pt(a.x, at.y), pt(b.x, at.y)],
                )
            }
            t if (t - 90.0).abs() < 0.01 => {
                let height = at.x - a.x;
                (
                    DimensionKind::Orthogonal { height, vertical: true },
                    b,
                    [pt(at.x, a.y), pt(at.x, b.y)],
                )
            }
            _ => {
                let along = Vec2::new(1.0, 0.0).rotated(turned);
                let way = along.scaled((b - a).vec().dot(along));
                let end = a + way.round();
                // KiCad counts the height to the right of the way from the start to the end.
                let height = way.cross(across) / way.length().max(1.0);
                let up = across - along.scaled(across.dot(along));
                let height = height.round() as Nm;
                (DimensionKind::Aligned { height }, end, [a + up.round(), end + up.round()])
            }
        };
        let mut d = self.dimension(p, layer, kind, a, end);
        let middle = pt((line[0].x + line[1].x) / 2, (line[0].y + line[1].y) / 2);
        d.text.position = middle;
        d.text_place = TextPlace::Inline;
        if let Some((at, wide)) = self.text_middle(p, &d)
            && at.distance(middle) > wide as f64 / 3.0
        {
            d.text.position = at;
            d.text_place = TextPlace::Manual;
        }
        let off = (d.text.angle.0 - turned.0).rem_euclid(180.0);
        d.text_aligned = off.min(180.0 - off) < 0.01;
        self.board.dimensions.push(d);
    }

    /// Where the way from the center to `knee`, the corner of the line to the text, meets the arc
    /// that is measured.
    fn rim(&mut self, p: &Props, center: Pt, knee: Pt) -> Pt {
        const NEAR: f64 = 1_000.0;
        let named =
            p.int("REFERENCE0PRIM").and_then(|n| self.doc.arcs.get(usize::try_from(n).ok()?));
        let named = named.into_iter().chain(&self.doc.arcs);
        let arcs = named.map(|a| (a.center, a.radius));
        let edge = super::edge::vertices(&self.doc.board).into_iter().filter_map(|v| v.arc);
        let mut all = arcs.chain(edge.map(|a| (a.center, a.radius)));
        let Some((_, radius)) = all.find(|(c, r)| c.distance(center) < NEAR && *r > 0) else {
            let text = "Dimensions of a radius whose arc is not there any more. Check their value";
            self.report.item(
                Level::Changed,
                text,
                format!("{:.2} mm", center.distance(knee) / 1e6),
            );
            return knee;
        };
        let way = (knee - center).vec();
        center + way.scaled(radius as f64 / way.length().max(1.0)).round()
    }

    fn radial(&mut self, p: &Props, layer: Layer, center: Pt, knee: Pt) {
        let rim = self.rim(p, center, knee);
        let leader = knee.distance(center) - rim.distance(center);
        let kind = DimensionKind::Radial { leader: leader.max(0.0).round() as Nm };
        let mut d = self.dimension(p, layer, kind, center, rim);
        d.text.position = self.text_middle(p, &d).map_or(knee, |m| m.0);
        self.board.dimensions.push(d);
    }

    /// A text with an arrow to something.
    fn leader(&mut self, p: &Props, layer: Layer, way: &[Pt]) {
        let start = way[0];
        let end = way.get(1).copied().unwrap_or(start);
        let frame = match p.text("SHAPE") {
            "Round" => TextFrame::Circle,
            "Rectangle" | "Square" => TextFrame::Rect,
            _ => TextFrame::None,
        };
        let mut d = self.dimension(p, layer, DimensionKind::Leader { frame }, start, end);
        let text = p.text("TEXTFORMAT").to_owned();
        (d.format.prefix, d.format.suffix) = (String::new(), String::new());
        d.text.text.clone_from(&text);
        d.format.instead = Some(text);
        if let Some((at, _)) = self.text_middle(p, &d) {
            d.text.position = at;
        }
        // KiCad's go to the text after one corner. The others become lines.
        for w in way[1.min(way.len())..].windows(2) {
            self.board.drawings.push(Drawing::line(
                Geometry::Line(w[0], w[1]),
                d.line_width,
                layer,
            ));
        }

        self.board.dimensions.push(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Document;

    fn one(text: &str) -> Dimension {
        let mut doc = Document::default();
        let all = "|LAYER=TOPOVERLAY|LINEWIDTH=10mil|TEXTHEIGHT=60mil|TEXTLINEWIDTH=6mil|TEXTPRECISION=2\
                   |TEXTDIMENSIONUNIT=Millimeters|TEXTSUFFIX=mm|ARROWSIZE=60mil";
        doc.dimensions = vec![Props::parse(format!("{all}{text}").as_bytes())];
        doc.board = Props::parse(b"|LAYER1NAME=Top|LAYER1NEXT=32|LAYER32NAME=Bot|LAYER32NEXT=0");
        super::super::convert(&doc).board.dimensions.remove(0)
    }

    #[test]
    fn straight_ones_keep_both_ends() {
        let d = one(
            "|DIMENSIONKIND=1|ANGLE=180|X1=100mil|Y1=300mil|REFERENCES_COUNT=2|REFERENCE0POINTX=100mil\
             |REFERENCE0POINTY=100mil|REFERENCE1POINTX=1100mil|REFERENCE1POINTY=200mil",
        );
        assert_eq!(d.kind, DimensionKind::Orthogonal { height: -5_080_000, vertical: false });
        assert_eq!((d.start, d.end), (pt(2_540_000, -2_540_000), pt(27_940_000, -5_080_000)));
        assert_eq!(d.text.text, "25.40mm");
        assert_eq!(d.text.position, pt(15_240_000, -7_620_000));
    }

    #[test]
    fn slanted_ones_have_a_height() {
        let d = one(
            "|DIMENSIONKIND=1|ANGLE=45|X1=0mil|Y1=100mil|REFERENCES_COUNT=2|REFERENCE0POINTX=50mil\
             |REFERENCE0POINTY=50mil|REFERENCE1POINTX=150mil|REFERENCE1POINTY=150mil",
        );
        // The line lies on the left of the way to the upper right.
        let height = -(50.0 * 2f64.sqrt() * 25_400.0) as Nm;
        let DimensionKind::Aligned { height: found } = d.kind else { panic!("{:?}", d.kind) };
        assert!((found - height).abs() < 5, "{found} {height}");
        assert!(d.end.distance(pt(3_810_000, -3_810_000)) < 5.0);
    }
}
