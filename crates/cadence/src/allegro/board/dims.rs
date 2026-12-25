//! Dimensions and groups. A dimension is a symbol with lines, arrows and texts, and a table says
//! between which places it measures.

use super::draw::{self, Stroke, angle};
use super::{Converter, layers};
use crate::allegro::blocks::{Block, Key, Placed, Value};
use ecad_geom::{Geometry, Nm, Pt, Vec2};
use ecad_import::board::*;

/// The kind of the tables of dimensions, and their field with the places.
const TABLE: u16 = 0x23;
const PLACES: u16 = 0x2f4;

/// Kinds of tables that are groups to work with: those people made, drawings, and the legends of
/// drills and layers.
const GROUPS: [u16; 3] = [0x01, 0x11, 0x110];

/// Whether the program made a symbol with this name for a dimension or a note.
pub fn is_dimension(name: &str) -> bool {
    let name = name.to_uppercase();
    name.ends_with("_DIMENSION") || matches!(&name[..], "LEADER" | "DATUM_REFERENCE" | "BALLOON")
}

/// Splits a text at the number that is this length in one of the units.
fn live(text: &str, length: f64, units: &[Units]) -> Option<DimensionFormat> {
    let is_number = |c: char| c.is_ascii_digit() || c == '.';
    let mut start = 0;
    while let Some(from) = text[start..].find(is_number).map(|i| i + start) {
        let len = text[from..].find(|c| !is_number(c)).unwrap_or(text.len() - from);
        let number = &text[from..from + len];
        start = from + len;
        let precision = number.split_once('.').map_or(0, |(_, after)| after.len());
        if precision > 5 || number.contains("..") {
            continue;
        }
        let full = if number.starts_with('.') { format!("0{number}") } else { number.to_owned() };
        for unit in units {
            let one = match unit {
                Units::Inch => 25.4e6,
                Units::Mils => 25.4e3,
                _ => 1e6,
            };
            if format!("{:.precision$}", length / one) == full {
                return Some(DimensionFormat {
                    prefix: text[..from].to_owned(),
                    suffix: text[start..].to_owned(),
                    units: *unit,
                    units_style: UnitsStyle::None,
                    precision,
                    instead: None,
                    trim_zeroes: false,
                });
            }
        }
    }
    None
}

/// How much of everything the board has.
pub struct Counts([usize; 7]);

impl Converter<'_> {
    /// The group that something is in.
    fn group(&mut self, key: Key) -> Option<usize> {
        let (table, name) =
            self.groups.get(&key)?.iter().find_map(|g| match self.file.get(*g) {
                Some(Block::Table(t)) if GROUPS.contains(&t.kind) => {
                    Some((*g, self.file.string(t.name).trim()))
                }
                _ => None,
            })?;
        if let Some(known) = self.made.get(&table) {
            return Some(*known);
        }
        let new = self.new_group(name);
        self.made.insert(table, new);
        Some(new)
    }

    fn new_group(&mut self, name: &str) -> usize {
        self.board.groups.push(name.to_owned());
        self.board.groups.len() - 1
    }

    pub fn counts(&self) -> Counts {
        let b = &self.board;
        Counts([
            b.footprints.len(),
            b.tracks.len(),
            b.vias.len(),
            b.zones.len(),
            b.drawings.len(),
            b.texts.len(),
            b.dimensions.len(),
        ])
    }

    /// Puts what is new since then into the group that `key` is in.
    pub fn join_group(&mut self, key: Key, since: &Counts) {
        if self.groups.contains_key(&key)
            && let Some(group) = self.group(key)
        {
            self.join(group, since);
        }
    }

    fn join(&mut self, group: usize, since: &Counts) {
        let [footprints, tracks, vias, zones, drawings, texts, dimensions] = since.0;
        let (b, group) = (&mut self.board, Some(group));
        b.footprints[footprints..].iter_mut().for_each(|i| i.group = group);
        b.tracks[tracks..].iter_mut().for_each(|i| i.group = group);
        b.vias[vias..].iter_mut().for_each(|i| i.group = group);
        b.zones[zones..].iter_mut().for_each(|i| i.group = group);
        b.drawings[drawings..].iter_mut().for_each(|i| i.group = group);
        b.texts[texts..].iter_mut().for_each(|i| i.group = group);
        b.dimensions[dimensions..].iter_mut().for_each(|i| i.group = group);
    }

    /// Takes over a symbol that is only a dimension, as a real one if it is straight.
    pub fn dimension(&mut self, key: Key, p: &Placed) {
        let (file, since) = (self.file, self.counts());
        if !self.linear(key, p) {
            for first in [p.graphics, p.others, p.areas, p.texts] {
                for (own, b) in file.from(first, key) {
                    if self.drawn.insert(own) {
                        self.board_drawing(own, b);
                    }
                }
            }
        }
        let new = self.counts();
        if new.0.iter().sum::<usize>() > since.0.iter().sum::<usize>() + 1 {
            let group = self.new_group("Dimension");
            self.join(group, &since);
        }
    }

    /// A dimension between two places. `false` if it is something else.
    fn linear(&mut self, key: Key, p: &Placed) -> bool {
        let file = self.file;
        let Some(ends) = self.measured(key) else { return false };
        // The places in the table can be those before the symbol was moved.
        let start = file.place(p.at);
        let end = start + (ends[1] - ends[0]);
        let turn = angle(p.angle);
        let along = Vec2::new(1.0, 0.0).rotated(turn);
        let across = Vec2::new(-along.y, along.x);
        let length = (end - start).vec().dot(along);
        let near = |a: f64, b: f64| (a - b).abs() <= (file.head.unit * 3.0).max(1_000.0);
        if near(length, 0.0) {
            return false;
        }
        // The lines, each group by itself.
        let mut lines: Vec<Vec<Stroke>> = Vec::new();
        let (mut keys, mut layer) = (Vec::new(), None);
        for (own, b) in [p.graphics, p.others, p.areas].into_iter().flat_map(|f| file.from(f, key))
        {
            let Block::Graphic(g) = b else { return false };
            if *layer.get_or_insert(g.on) != g.on {
                return false;
            }
            keys.push(own);
            lines.push(draw::strokes(file, g.first, own).collect());
        }
        let Some(on) = layer else { return false };
        let Some(layer) = self.layers.get(on).filter(|_| !layers::is_noise(on)) else {
            return false;
        };
        let places = |all: &[Stroke]| -> Vec<Vec2> {
            let ends = all.iter().filter_map(|s| match s.geometry {
                Geometry::Line(a, b) => Some([a, b]),
                _ => None,
            });
            let own =
                |p: Pt| Vec2::new((p - start).vec().dot(along), (p - start).vec().dot(across));
            ends.flatten().map(own).collect()
        };
        // Arrows end where the lines from both places meet the line between them.
        let arrows: Vec<Vec<Vec2>> =
            lines.iter().filter(|l| l.len() > 1).map(|l| places(l)).collect();
        let tips = |x: f64| arrows.iter().flatten().filter(move |p| near(p.x, x));
        let height = tips(0.0).find(|a| tips(length).any(|b| near(a.y, b.y)));
        let Some(height) = height.map(|p| p.y) else { return false };
        let arrow = arrows.iter().find(|a| a.iter().any(|p| near(p.x, 0.0) && near(p.y, height)));
        let far = arrow.into_iter().flatten().map(|p| p.x * length.signum());
        let far = far.max_by(|a, b| a.abs().total_cmp(&b.abs())).unwrap_or(0.0);
        // How far the other lines stay away from the places, and how far they go on.
        let base = (end - start).vec().dot(across);
        let (mut away, mut over) = (f64::MAX, 0.0f64);
        for l in lines.iter().filter(|l| l.len() == 1).map(|l| places(l)) {
            let [a, b] = l[..] else { continue };
            for (x, from) in [(0.0, 0.0), (length, base)] {
                if near(a.x, x) && near(b.x, x) && !near(a.y, b.y) {
                    let up = (height - from).signum();
                    away = away.min(((a.y - from) * up).min((b.y - from) * up));
                    over = over.max(((a.y - height) * up).max((b.y - height) * up));
                }
            }
        }
        let mut texts = Vec::new();
        for (own, b) in file.from(p.texts, key) {
            keys.push(own);
            let Block::Text(t) = b else { continue };
            texts.extend(self.text(t, layer).filter(|_| t.on == on));
        }
        let metric = file.length(1_000.into()) % 127 != 0;
        let units = if metric {
            [Units::Mm, Units::Inch, Units::Mils]
        } else {
            [Units::Inch, Units::Mils, Units::Mm]
        };
        let formats = units.iter().flat_map(|u| {
            texts.iter().enumerate().map(|(i, t)| (i, live(&t.text, length.abs(), &[*u])))
        });
        let known = formats.filter_map(|(i, f)| Some((i, f?))).next();
        let (main, format) = match known {
            Some(known) => known,
            None => {
                let Some(first) = texts.first() else { return false };
                let instead = Some(first.text.clone());
                let empty = String::new();
                let format = DimensionFormat {
                    prefix: empty.clone(),
                    suffix: empty,
                    units: units[0],
                    units_style: UnitsStyle::None,
                    precision: 2,
                    instead,
                    trim_zeroes: false,
                };
                (0, format)
            }
        };
        self.drawn.extend(keys);
        let text = texts.remove(main);
        self.board.texts.extend(texts);
        let straight = |v: f64| near(v * length.abs(), 0.0);
        let round = |v: f64| v.round() as Nm;
        let (kind, end) = if straight(along.y) {
            (DimensionKind::Orthogonal { height: round(height * across.y), vertical: false }, end)
        } else if straight(along.x) {
            (DimensionKind::Orthogonal { height: round(height * across.x), vertical: true }, end)
        } else {
            // KiCad counts the height to the right of the way from the start to the end.
            let height = round(height * length.signum());
            (DimensionKind::Aligned { height }, start + along.scaled(length).round())
        };
        let width = lines.iter().flatten().map(|s| s.width).max().unwrap_or(0);
        self.board.dimensions.push(Dimension {
            kind,
            start,
            end,
            layer,
            text,
            text_place: TextPlace::Manual,
            text_aligned: false,
            format,
            line_width: if width > 0 { width } else { draw::usual_width(layer) },
            arrow_length: round(far.abs()),
            inward: far < 0.0,
            extension_offset: if away < f64::MAX { round(away.max(0.0)) } else { 0 },
            extension_height: round(over),
            locked: false,
            group: None,
        });
        true
    }

    /// Both places that a dimension measures.
    fn measured(&self, key: Key) -> Option<[Pt; 2]> {
        let fields = self.groups.get(&key)?.iter().find_map(|g| match self.file.get(*g) {
            Some(Block::Table(t)) if t.kind == TABLE => self.file.field(t.fields, *g, PLACES),
            _ => None,
        });
        let Value::List(all) = fields? else { return None };
        let all: Vec<i32> = all.iter().map(|v| *v as i32).collect();
        // Each is a place on something, and the way from there to its end.
        let at = |i: usize| {
            self.file
                .place([all[i].saturating_add(all[i + 2]), all[i + 1].saturating_add(all[i + 3])])
        };
        (all.len() == 15).then(|| [at(4), at(8)])
    }
}
