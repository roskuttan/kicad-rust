//! Moves, turns and mirrors items by changing the coordinates in the file's tree. The rules are
//! those of the `Move`, `Rotate` and `Flip` functions of KiCad's items.

use crate::edit::{Edit, EditError, set_same_kind};
use crate::read::{Names, Reader, since};
use ecad_geom::{Angle, Arc, MM, Nm, Pt, Transform, format_mm, parse_mm, pt};
use ecad_sexpr::{Doc, Kind, NodeId};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Motion {
    Slide(Pt),
    Turn {
        about: Pt,
        angle: Angle,
    },
    /// To the other side of the board, turned over around a level line.
    Mirror {
        y: Nm,
    },
}

impl Motion {
    fn point(&self, p: Pt) -> Pt {
        match *self {
            Motion::Slide(by) => p + by,
            Motion::Turn { about, angle } => (p - about).rotated(angle) + about,
            Motion::Mirror { y } => pt(p.x, 2 * y - p.y),
        }
    }

    /// The new direction of something that is read, which a mirror also turns by half.
    fn reading(&self, a: Angle) -> Angle {
        match *self {
            Motion::Slide(_) => a,
            Motion::Turn { angle, .. } => a + angle,
            Motion::Mirror { .. } => Angle(180.0 - a.0),
        }
    }

    fn is_mirror(&self) -> bool {
        matches!(self, Motion::Mirror { .. })
    }
}

/// How the coordinates of one item follow a motion on the board.
#[derive(Clone, Copy)]
pub(crate) struct Frame {
    motion: Motion,
    place: Place,
}

#[derive(Clone, Copy)]
enum Place {
    /// Coordinates are those of the board.
    Board,
    /// Part of a footprint that moves as a whole. Holds its transform after the motion.
    Carried(Transform),
    /// Part of a footprint that itself stays where it is.
    Part(Transform),
}

impl Frame {
    pub fn board(motion: Motion) -> Frame {
        Frame {
            motion,
            place: Place::Board,
        }
    }

    pub fn part(motion: Motion, footprint: Transform) -> Frame {
        Frame {
            motion,
            place: Place::Part(footprint),
        }
    }

    /// For coordinates in the item's own frame: the footprint, if it has one.
    fn stored(&self, p: Pt) -> Pt {
        match (self.place, self.motion) {
            (Place::Board, m) => m.point(p),
            (Place::Carried(_), Motion::Mirror { .. }) => pt(p.x, -p.y),
            (Place::Carried(_), _) => p,
            (Place::Part(t), m) => t.invert(m.point(t.apply(p))),
        }
    }

    /// The board position of a stored point, after the motion.
    fn on_board(&self, stored: Pt) -> Pt {
        match self.place {
            Place::Board => stored,
            Place::Carried(t) | Place::Part(t) => t.apply(stored),
        }
    }

    /// For angles that count from the footprint's own.
    fn relative(&self, a: Angle) -> Angle {
        match (self.place, self.motion) {
            (Place::Carried(_), Motion::Slide(_) | Motion::Turn { .. }) => a,
            _ => self.motion.reading(a),
        }
    }

    /// The turn that shapes in the item's own frame have to make.
    fn turn(&self) -> Angle {
        match (self.place, self.motion) {
            (Place::Carried(_), _) => Angle::ZERO,
            (_, Motion::Turn { angle, .. }) => angle,
            _ => Angle::ZERO,
        }
    }
}

/// An angle from 0 up to 360.
fn full(a: Angle) -> Angle {
    a.normalized()
}

/// An angle over -180 and up to 180.
fn half(a: Angle) -> Angle {
    let a = a.normalized().0;
    Angle(if a > 180.0 { a - 360.0 } else { a })
}

fn upright(a: Angle) -> Angle {
    let a = full(a).0;
    Angle(if a > 90.0 && a <= 270.0 { a - 180.0 } else { a })
}

/// As KiCad writes it: at most ten digits.
fn format_angle(a: Angle) -> String {
    let digits = if a.0.abs() >= 100.0 { 7 } else { 8 };
    let s = format!("{:.digits$}", a.0);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".to_owned()
    } else {
        s.to_owned()
    }
}

const POINTS: [&str; 6] = ["start", "mid", "end", "center", "at", "xy"];

impl Edit<'_> {
    fn doc(&mut self) -> &mut Doc {
        &mut self.board.doc
    }

    pub(crate) fn footprint_transform(&self, node: NodeId) -> Transform {
        let b = &*self.board;
        Reader::resume(&b.doc, b.version, Names::default(), Vec::new()).transform(node)
    }

    pub(crate) fn move_item(&mut self, n: NodeId, f: &Frame) -> Result<(), EditError> {
        let head = self.board.doc.head(n).unwrap_or("").to_owned();
        // These are always stored where they are on the board.
        let on_board = Frame::board(f.motion);
        let f = if matches!(&*head, "barcode" | "dimension") {
            &on_board
        } else {
            f
        };
        match head.as_str() {
            "footprint" | "module" => return self.move_footprint(n, f),
            "gr_text" | "fp_text" | "property" => self.move_text(n, f),
            "gr_text_box" | "fp_text_box" => self.move_text_box(n, f),
            "table" => self.move_table(n, f),
            "dimension" => self.move_dimension(n, f),
            "zone" => self.move_zone(n, f),
            "pad" => self.move_pad(n, f),
            "barcode" => {
                self.move_points(n, &|p| f.stored(p));
                self.move_angle(n, |a| f.motion.reading(a));
            }
            "image" => {
                if f.motion.is_mirror() {
                    let why = "pictures cannot be put on the other side yet";
                    return Err(EditError::Unsupported(n, why));
                }
                self.move_points(n, &|p| f.stored(p));
                self.add_to_number(n, "rotate", f.turn());
            }
            "via" => {
                self.move_points(n, &|p| f.stored(p));
                if f.motion.is_mirror() {
                    self.flip_via(n);
                }
            }
            "gr_rect" | "fp_rect" if f.turn().0 % 90.0 != 0.0 => self.turn_rect(n, f),
            _ => self.move_shape(n, f),
        }
        // Points are the same on both sides.
        if f.motion.is_mirror() && head != "point" {
            self.flip_layers(n);
        }
        Ok(())
    }

    fn move_footprint(&mut self, n: NodeId, f: &Frame) -> Result<(), EditError> {
        let old = self.footprint_transform(n);
        let rotate = match f.motion {
            Motion::Slide(_) => old.rotate,
            Motion::Turn { angle, .. } => half(old.rotate + angle),
            Motion::Mirror { .. } => half(-old.rotate),
        };
        let new = Transform {
            translate: f.motion.point(old.translate),
            rotate,
            ..old
        };
        let doc = self.doc();
        if let Some(t) = doc.find(n, "transform") {
            if let Some(p) = doc.find(t, "translate") {
                set_point(doc, p, new.translate);
            }
            set_number(doc, t, "rotate", new.rotate);
        } else if let Some(at) = doc.find(n, "at") {
            set_point(doc, at, new.translate);
            set_at_angle(doc, at, new.rotate);
        }
        let inner = Frame {
            motion: f.motion,
            place: Place::Carried(new),
        };
        let doc = &self.board.doc;
        let parts: Vec<NodeId> = doc
            .args(n)
            .filter(|&c| match doc.head(c) {
                Some("property") => doc.find(c, "at").is_some(),
                Some("pad" | "zone" | "table" | "dimension" | "barcode" | "point" | "image") => {
                    true
                }
                Some(h) => h.starts_with("fp_"),
                None => false,
            })
            .collect();
        for part in parts {
            self.move_item(part, &inner)?;
        }
        if f.motion.is_mirror() {
            let doc = &self.board.doc;
            // An extruded body stands on one side.
            let own = doc
                .args(n)
                .filter(|&c| matches!(doc.head(c), Some("layer")));
            let models = doc
                .find_all(n, "model")
                .filter_map(|m| doc.find(m, "layer"));
            let layers: Vec<NodeId> = own.chain(models).collect();
            layers.into_iter().for_each(|l| self.flip_layer_names(l));
        }
        Ok(())
    }

    fn move_text(&mut self, n: NodeId, f: &Frame) {
        let doc = &self.board.doc;
        let at = doc.find(n, "at");
        let bare = |l: NodeId| doc.args(l).any(|a| doc.raw(a) == "unlocked");
        let locked_upright = bare(n) || at.is_some_and(bare) || yes(doc, n, "unlocked");
        let keep_upright = !matches!(f.place, Place::Board) && !locked_upright;
        let old = at.map_or(Angle::ZERO, |at| at_angle(doc, at));
        let new = full(f.motion.reading(old));
        if let Some(at) = at {
            let p = f.stored(point(doc, at));
            let doc = self.doc();
            set_point(doc, at, p);
            if !matches!(f.motion, Motion::Slide(_)) {
                set_at_angle(doc, at, new);
            }
        }
        let drawn = |a| if keep_upright { upright(a) } else { a };
        let anchor = at
            .map(|at| f.on_board(point(&self.board.doc, at)))
            .unwrap_or_default();
        // Letters that keep upright turn by another half where they would end on their head.
        let over = half(drawn(new) - f.motion.reading(drawn(old))).0.abs() > 90.0;
        self.move_letters(n, f, over.then_some(anchor), drawn(new));
        self.mirror_text(n, f);
    }

    /// Moves the outlines of letters that are kept in the file for fonts others may not have.
    fn move_letters(&mut self, n: NodeId, f: &Frame, half_about: Option<Pt>, drawn: Angle) {
        let doc = &mut self.board.doc;
        let Some(cache) = doc.find(n, "render_cache") else {
            return;
        };
        self.move_points(cache, &|p| {
            let p = f.motion.point(p);
            half_about.map_or(p, |c| c + c - p)
        });
        let doc = self.doc();
        if !matches!(f.motion, Motion::Slide(_))
            && let Some(a) = doc.arg(cache, 1).filter(|&a| doc.kind(a) == Kind::Atom)
        {
            set_atom(doc, a, &format_angle(drawn));
        }
    }

    /// Text reads mirrored on the other side, except on layers that are the same from both.
    /// Tells whether it was mirrored.
    fn mirror_text(&mut self, n: NodeId, f: &Frame) -> bool {
        if !f.motion.is_mirror() {
            return false;
        }
        let names = &self.board.names.layers;
        let doc = &self.board.doc;
        let layer = |n| {
            let name = doc.text(doc.arg(doc.find(n, "layer")?, 0)?);
            names
                .get(&*name)
                .copied()
                .or_else(|| crate::Layer::from_name(&name))
        };
        let Some(layer) = layer(n) else { return false };
        if !layer.is_copper() && self.board.opposite(layer) == layer {
            // The kept letters are of no use: they were mirrored and the text is not.
            self.doc()
                .remove_where(n, |doc, c| doc.head(c) == Some("render_cache"));
            return false;
        }
        let doc = self.doc();
        let effects = child(doc, n, "effects");
        let justify = child(doc, effects, "justify");
        match doc.args(justify).find(|&a| doc.raw(a) == "mirror") {
            Some(_) if doc.args(justify).count() == 1 => {
                doc.remove(effects, justify);
            }
            Some(mirror) => {
                doc.remove(justify, mirror);
            }
            None => {
                let mirror = doc.new_atom("mirror");
                doc.append(justify, mirror);
            }
        }
        true
    }

    /// Boxes are stored level, with the angle of their text to turn them around their middle.
    fn move_text_box(&mut self, n: NodeId, f: &Frame) {
        let doc = &self.board.doc;
        let slides = matches!(f.motion, Motion::Slide(_));
        let old = number(doc, n, "angle");
        let base = match f.place {
            Place::Board => Angle::ZERO,
            Place::Carried(t) | Place::Part(t) => t.rotate,
        };
        let new = match f.place {
            Place::Part(t) => full(f.motion.reading(old + t.rotate) - t.rotate),
            _ => full(f.relative(old)),
        };
        if let (Some(start), Some(end)) = (doc.find(n, "start"), doc.find(n, "end")) {
            let (a, b) = (point(doc, start), point(doc, end));
            let (a, b) = if f.motion.is_mirror() {
                (f.stored(a), f.stored(b))
            } else {
                let middle = pt((a.x + b.x) / 2, (a.y + b.y) / 2);
                let by = f.stored(middle) - middle;
                (a + by, b + by)
            };
            let doc = self.doc();
            set_point(doc, start, a);
            set_point(doc, end, b);
        } else {
            self.move_shape(n, f);
        }
        if !slides {
            set_number(self.doc(), n, "angle", new);
        }
        self.move_letters(n, f, None, full(new + base));
        // Mirrored text starts on the right, with the space that was on its left.
        if self.mirror_text(n, f)
            && let Some(m) = self.board.doc.find(n, "margins")
        {
            let doc = self.doc();
            if let [left, _, right, _] = children(doc, m)[..] {
                let (l, r) = (doc.raw(left).to_owned(), doc.raw(right).to_owned());
                set_atom(doc, left, &r);
                set_atom(doc, right, &l);
            }
        }
    }

    fn move_table(&mut self, n: NodeId, f: &Frame) {
        let doc = &self.board.doc;
        let Some(list) = doc.find(n, "cells") else {
            return;
        };
        let cells: Vec<NodeId> = doc.find_all(list, "table_cell").collect();
        let columns = number(doc, n, "column_count").0 as usize;
        // Each row in parts: a cell and the cells it covers to its right.
        let mut parts: Vec<Vec<&[NodeId]>> = Vec::new();
        for row in cells.chunks(columns.max(1)) {
            let mut spans = Vec::new();
            let mut i = 0;
            while i < row.len() {
                let end = (i + (number(doc, row[i], "span").0 as usize).max(1)).min(row.len());
                spans.push(&row[i..end]);
                i = end;
            }
            parts.push(spans);
        }
        if f.motion.is_mirror() {
            parts
                .iter()
                .flatten()
                .for_each(|part| mirror_covered(&mut self.board.doc, part));
        }
        for &c in &cells {
            self.move_text_box(c, f);
        }
        if !f.motion.is_mirror() {
            return;
        }
        // The text now reads the other way, so the last column comes first.
        let order: Vec<NodeId> = parts
            .iter()
            .flat_map(|row| row.iter().rev().copied().flatten().copied())
            .collect();
        let doc = self.doc();
        reorder(doc, list, &order);
        if let Some(widths) = doc.find(n, "column_widths") {
            let mut all: Vec<NodeId> = doc.args(widths).collect();
            all.reverse();
            reorder(doc, widths, &all);
        }
    }

    fn move_dimension(&mut self, n: NodeId, f: &Frame) {
        let doc = &self.board.doc;
        let text = doc.find(n, "gr_text");
        let word = |name| {
            doc.find(n, name)
                .and_then(|c| doc.arg(c, 0))
                .map(|a| doc.raw(a))
        };
        let orthogonal = word("type") == Some("orthogonal");
        let vertical = word("orientation").is_some_and(|w| w != "0");
        // Quarter turns, as near as the angle comes to them. What these measure along is an axis of
        // the board, even in a footprint.
        let turn = match f.motion {
            Motion::Turn { angle, .. } => half(angle).0,
            _ => 0.0,
        };
        let quarters = match turn {
            a if a > 45.0 && a <= 135.0 => 1,
            a if (-135.0..-45.0).contains(&a) => -1,
            a if a.abs() > 135.0 => 2,
            _ => 0,
        };
        let turned_height = match quarters {
            1 => vertical,
            -1 => !vertical,
            2 => true,
            _ => false,
        };
        let negate = match (f.motion.is_mirror(), orthogonal) {
            (true, true) => !vertical,
            (true, false) => true,
            (false, true) => turned_height,
            (false, false) => false,
        };
        for c in children(doc, n) {
            if Some(c) != text {
                let is_point = self.board.doc.head(c).is_some_and(|h| POINTS.contains(&h));
                if is_point {
                    let doc = self.doc();
                    let p = f.stored(point(doc, c));
                    set_point(doc, c, p);
                } else {
                    self.move_points(c, &|p| f.stored(p));
                }
            }
        }
        if let Some(text) = text {
            self.move_text(text, f);
        }
        let doc = self.doc();
        if negate
            && let Some(h) = doc.find(n, "height").and_then(|h| doc.arg(h, 0))
            && let Some(v) = parse_mm(doc.raw(h))
        {
            set_atom(doc, h, &format_mm(-v));
        }
        if orthogonal && quarters % 2 != 0 {
            let new = Angle(if vertical { 0.0 } else { 1.0 });
            set_number(doc, n, "orientation", new);
        }
    }

    fn move_zone(&mut self, n: NodeId, f: &Frame) {
        // Fills are always on the board, and outlines were too before footprints could stretch.
        let on_board = self.board.version < since::LIB_FRAME_ZONES;
        for c in children(&self.board.doc, n) {
            if self.board.doc.head(c) == Some("polygon") && !on_board {
                self.move_points(c, &|p| f.stored(p));
            } else {
                self.move_points(c, &|p| f.motion.point(p));
            }
        }
        if f.motion.is_mirror() {
            let doc = &self.board.doc;
            let fill = doc.find(n, "fill");
            let thieving = fill.and_then(|c| doc.find(c, "thieving"));
            for (parent, name) in [(fill, "hatch_orientation"), (thieving, "orientation")] {
                let doc = self.doc();
                if let Some(parent) = parent.filter(|&p| doc.find(p, name).is_some()) {
                    let a = number(doc, parent, name);
                    set_number(doc, parent, name, full(-a));
                }
            }
        }
    }

    fn move_pad(&mut self, n: NodeId, f: &Frame) {
        let doc = self.doc();
        let Some(at) = doc.find(n, "at") else { return };
        let p = f.stored(point(doc, at));
        set_point(doc, at, p);
        let old = at_angle(doc, at);
        match f.motion {
            Motion::Slide(_) => {}
            Motion::Turn { angle, .. } => set_at_angle(doc, at, full(old + angle)),
            Motion::Mirror { .. } => {
                set_at_angle(doc, at, full(-old));
                self.flip_pad(n);
            }
        }
    }

    // ---- shapes ----------------------------------------------------------------------------

    fn move_shape(&mut self, n: NodeId, f: &Frame) {
        self.move_points(n, &|p| f.stored(p));
        let mirror = f.motion.is_mirror();
        self.move_ellipse(n, f.turn(), mirror);
        if mirror {
            mirror_old_arc(self.doc(), n);
        }
    }

    fn move_ellipse(&mut self, n: NodeId, turn: Angle, mirror: bool) {
        let doc = self.doc();
        if doc.find(n, "major_radius").is_none() {
            return;
        }
        // The angles of ellipses count the other way round.
        let old = number(doc, n, "rotation_angle");
        let new = half(if mirror { -old } else { old - turn });
        if full(new).0 != full(old).0 {
            set_number(doc, n, "rotation_angle", new);
        }
        if mirror && doc.find(n, "start_angle").is_some() {
            let (from, to) = (number(doc, n, "start_angle"), number(doc, n, "end_angle"));
            set_number(doc, n, "start_angle", -to);
            set_number(doc, n, "end_angle", -from);
        }
    }

    /// A rectangle that is not in line with the axes any more becomes an outline.
    fn turn_rect(&mut self, n: NodeId, f: &Frame) {
        let doc = self.doc();
        let (Some(start), Some(end)) = (doc.find(n, "start"), doc.find(n, "end")) else {
            return;
        };
        let (a, b) = (point(doc, start), point(doc, end));
        let (min, max) = (
            pt(a.x.min(b.x), a.y.min(b.y)),
            pt(a.x.max(b.x), a.y.max(b.y)),
        );
        let radius = doc
            .find(n, "radius")
            .and_then(|r| parse_mm(doc.raw(doc.arg(r, 0)?)));
        let radius = radius
            .unwrap_or(0)
            .clamp(0, (max.x - min.x).min(max.y - min.y) / 2);
        let show = |p: Pt| {
            let p = f.stored(p);
            format!("{} {}", format_mm(p.x), format_mm(p.y))
        };
        let mut pts = String::from("(pts");
        for (corner, right, down) in [
            (min, false, false),
            (pt(max.x, min.y), true, false),
            (max, true, true),
            (pt(min.x, max.y), false, true),
        ] {
            if radius == 0 {
                pts += &format!(" (xy {})", show(corner));
                continue;
            }
            let into = |by: Nm, back: bool| if back { -by } else { by };
            let on_side = corner + pt(0, into(radius, down));
            let on_level = corner + pt(into(radius, right), 0);
            let cut = (radius as f64 * (1.0 - std::f64::consts::FRAC_1_SQRT_2)).round() as Nm;
            let mid = corner + pt(into(cut, right), into(cut, down));
            // Clockwise around the rectangle.
            let clockwise = right == down;
            let (start, end) = if clockwise {
                (on_side, on_level)
            } else {
                (on_level, on_side)
            };
            let arc = Arc { start, mid, end };
            pts += &format!(
                " (arc (start {}) (mid {}) (end {}))",
                show(arc.start),
                show(arc.mid),
                show(arc.end)
            );
        }
        pts.push(')');
        let filled = doc.find(n, "fill").is_some();
        let stroke = doc.find(n, "stroke").unwrap_or(n);
        let width = doc
            .find(stroke, "width")
            .and_then(|w| parse_mm(doc.raw(doc.arg(w, 0)?)));
        let pts = doc.new_from_text(&pts).expect("valid by construction");
        doc.insert_after(start, pts);
        doc.remove_where(n, |doc, c| {
            matches!(doc.head(c), Some("start" | "end" | "radius"))
        });
        if let Some(head) = doc.children(n).next() {
            let name = if doc.raw(head) == "gr_rect" {
                "gr_poly"
            } else {
                "fp_poly"
            };
            set_atom(doc, head, name);
        }
        // Without a word on it an outline is filled, and a rectangle only if it has no line.
        if !filled && width.unwrap_or(MM) != 0 {
            let fill = doc
                .new_from_text("(fill none)")
                .expect("valid by construction");
            doc.append(n, fill);
        }
    }

    /// Changes every point in `n`, except in lists that have rules of their own.
    fn move_points(&mut self, n: NodeId, f: &dyn Fn(Pt) -> Pt) {
        let doc = &mut self.board.doc;
        let mut stack = vec![n];
        while let Some(n) = stack.pop() {
            for c in children(doc, n) {
                match doc.head(c) {
                    Some(h) if POINTS.contains(&h) => {
                        let p = f(point(doc, c));
                        set_point(doc, c, p);
                    }
                    Some("render_cache" | "effects" | "model" | "padstack" | "primitives") => {}
                    _ => stack.push(c),
                }
            }
        }
    }

    /// The third value of `(at x y angle)`.
    fn move_angle(&mut self, n: NodeId, f: impl Fn(Angle) -> Angle) {
        let doc = self.doc();
        if let Some(at) = doc.find(n, "at") {
            let (old, new) = (at_angle(doc, at), full(f(at_angle(doc, at))));
            if full(old).0 != new.0 {
                set_at_angle(doc, at, new);
            }
        }
    }

    fn add_to_number(&mut self, n: NodeId, name: &str, by: Angle) {
        if by.0 != 0.0 {
            let doc = self.doc();
            let new = full(number(doc, n, name) + by);
            set_number(doc, n, name, new);
        }
    }

    // ---- the other side --------------------------------------------------------------------

    /// Swaps the layers named anywhere in an item.
    fn flip_layers(&mut self, n: NodeId) {
        let through = {
            let doc = &self.board.doc;
            let types = ["blind", "buried", "micro"];
            doc.head(n) == Some("via")
                && !doc
                    .args(n)
                    .any(|a| types.contains(&doc.raw(a)) || doc.head(a) == Some("type"))
        };
        let mut stack = vec![(n, true)];
        while let Some((n, top)) = stack.pop() {
            for c in children(&self.board.doc, n) {
                match self.board.doc.head(c) {
                    // Names both ends, from the front.
                    Some("layers") if top && through => {}
                    Some("layer" | "layers" | "zone_layer_connections") => self.flip_layer_names(c),
                    // The pads' and vias' own rules did these.
                    Some("padstack" | "primitives" | "model") => {}
                    _ => stack.push((c, false)),
                }
            }
        }
        let doc = self.doc();
        if doc.head(n) == Some("via")
            && !through
            && let Some(l) = doc.find(n, "layers")
        {
            let mut ends: Vec<NodeId> = doc.args(l).collect();
            ends.reverse();
            reorder(doc, l, &ends);
        }
    }

    fn flip_layer_names(&mut self, list: NodeId) {
        let names: Vec<NodeId> = self.board.doc.args(list).collect();
        for a in names {
            let doc = &self.board.doc;
            if doc.kind(a) == Kind::List {
                continue;
            }
            let name = doc.text(a);
            let known = self.board.names.layers.get(&*name).copied();
            let Some(layer) = known.or_else(|| crate::Layer::from_name(&name)) else {
                continue;
            };
            let other = self.board.opposite(layer);
            if other != layer {
                let new = self.layer_name(other);
                set_same_kind(self.doc(), a, &new);
            }
        }
    }

    fn flip_via(&mut self, n: NodeId) {
        self.flip_sides(n);
        let doc = self.doc();
        if let Some(stack) = doc.find(n, "padstack") {
            if let Some(back) = back_layer(doc, stack) {
                inherit(doc, n, back, "size");
                exchange(doc, n, back, &["size"]);
            }
            self.flip_inner(stack);
        }
    }

    fn flip_pad(&mut self, n: NodeId) {
        self.flip_sides(n);
        let doc = self.doc();
        let stack = doc.find(n, "padstack");
        let layers: Vec<NodeId> = stack
            .into_iter()
            .flat_map(|s| doc.find_all(s, "layer"))
            .collect();
        for &copper in [n].iter().chain(&layers) {
            mirror_copper(self.doc(), copper);
        }
        let Some(stack) = stack else { return };
        let doc = self.doc();
        let Some(back) = back_layer(doc, stack) else {
            return self.flip_inner(stack);
        };
        let named_front = layers
            .iter()
            .any(|&l| doc.arg(l, 0).is_some_and(|a| doc.text(a) == "F.Cu"));
        if named_front {
            // The front is there twice: as a layer, and as the pad itself.
            let spare = doc.copy(back);
            swap_front_and_back(doc, n, spare);
            layers.into_iter().for_each(|l| self.flip_layer_names(l));
        } else {
            swap_front_and_back(doc, n, back);
            self.flip_inner(stack);
        }
    }

    /// The front of a pad stack is the pad itself, so only inner layers change their names here.
    fn flip_inner(&mut self, stack: NodeId) {
        let doc = &self.board.doc;
        let back = back_layer(doc, stack);
        let inner: Vec<NodeId> = doc
            .find_all(stack, "layer")
            .filter(|&l| Some(l) != back)
            .collect();
        for l in inner {
            self.flip_layer_names(l);
        }
    }

    /// Swaps what is set for each side of a pad or a via.
    fn flip_sides(&mut self, n: NodeId) {
        let doc = self.doc();
        for c in children(doc, n) {
            let Some(head) = doc.children(c).next() else {
                continue;
            };
            match doc.raw(head) {
                "front_post_machining" => set_atom(doc, head, "back_post_machining"),
                "back_post_machining" => set_atom(doc, head, "front_post_machining"),
                "tenting" | "covering" | "plugging" => {
                    let sides: Vec<NodeId> = doc
                        .args(c)
                        .filter_map(|a| match doc.kind(a) {
                            Kind::List => doc.children(a).next(),
                            _ => Some(a),
                        })
                        .collect();
                    for s in sides {
                        match doc.raw(s) {
                            "front" => set_atom(doc, s, "back"),
                            "back" => set_atom(doc, s, "front"),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// A cell over several columns stays in front of those it covers when a table is mirrored, so the
/// covered ones have to change places.
fn mirror_covered(doc: &mut Doc, part: &[NodeId]) {
    let corners = |doc: &Doc, n| {
        Some((
            point(doc, doc.find(n, "start")?),
            point(doc, doc.find(n, "end")?),
        ))
    };
    let boxes: Option<Vec<(Pt, Pt)>> = part.iter().map(|&c| corners(doc, c)).collect();
    let Some(mut boxes) = boxes.filter(|b| b.len() > 1) else {
        return;
    };
    // The first column, which the wide cell starts in.
    let (wide, covered) = (boxes[0], &boxes[1..]);
    let size = wide.1 - wide.0;
    let width = size.x - covered.iter().map(|(a, b)| b.x - a.x).sum::<Nm>();
    let height = covered[0].1.y - covered[0].0.y;
    let to_first = pt((width - size.x) / 2, (height - size.y) / 2);
    let middle = pt((wide.0.x + wide.1.x) / 2, (wide.0.y + wide.1.y) / 2)
        + to_first.rotated(number(doc, part[0], "angle"));
    let corner = middle - pt(width / 2, height / 2);
    boxes[0] = (corner, corner + pt(width, height));
    for (&cell, (a, b)) in part[1..].iter().zip(boxes.into_iter().rev().skip(1)) {
        if let (Some(start), Some(end)) = (doc.find(cell, "start"), doc.find(cell, "end")) {
            set_point(doc, start, a);
            set_point(doc, end, b);
        }
    }
}

fn back_layer(doc: &Doc, stack: NodeId) -> Option<NodeId> {
    doc.find_all(stack, "layer")
        .find(|&l| doc.arg(l, 0).is_some_and(|a| doc.text(a) == "B.Cu"))
}

/// Mirrors the copper of a pad, or of one layer of it, in the pad's own frame.
fn mirror_copper(doc: &mut Doc, n: NodeId) {
    let drill = doc.find(n, "drill").and_then(|d| doc.find(d, "offset"));
    let own = [doc.find(n, "offset"), doc.find(n, "rect_delta"), drill];
    for p in own.into_iter().flatten() {
        let v = point(doc, p);
        set_point(doc, p, pt(v.x, -v.y));
    }
    for a in doc
        .find(n, "chamfer")
        .map(|c| children(doc, c))
        .unwrap_or_default()
    {
        let other = match doc.raw(a) {
            "top_left" => "bottom_left",
            "bottom_left" => "top_left",
            "top_right" => "bottom_right",
            "bottom_right" => "top_right",
            _ => continue,
        };
        set_atom(doc, a, other);
    }
    let shapes = doc
        .find(n, "primitives")
        .map(|p| children(doc, p))
        .unwrap_or_default();
    for s in shapes {
        let mut stack = vec![s];
        while let Some(l) = stack.pop() {
            for c in children(doc, l) {
                if doc.head(c).is_some_and(|h| POINTS.contains(&h)) {
                    let v = point(doc, c);
                    set_point(doc, c, pt(v.x, -v.y));
                } else {
                    stack.push(c);
                }
            }
        }
        mirror_old_arc(doc, s);
    }
}

/// Arcs of KiCad 5 and older have an angle in place of a middle.
fn mirror_old_arc(doc: &mut Doc, n: NodeId) {
    let arc = doc
        .head(n)
        .is_some_and(|h| h.ends_with("_arc") && !h.contains("ellipse"));
    if arc && doc.find(n, "mid").is_none() && doc.find(n, "angle").is_some() {
        let a = number(doc, n, "angle");
        set_number(doc, n, "angle", -a);
    }
}

fn swap_front_and_back(doc: &mut Doc, pad: NodeId, back: NodeId) {
    // The pad names its shape right away: `(pad "1" smd rect ...)`.
    if let Some(front) = doc.arg(pad, 2) {
        let name = doc.raw(front).to_owned();
        match doc.find(back, "shape").and_then(|s| doc.arg(s, 0)) {
            Some(b) => {
                let other = doc.raw(b).to_owned();
                set_atom(doc, front, &other);
                set_atom(doc, b, &name);
            }
            None => {
                // A layer without a shape has that of the front.
                let shape = doc.new_from_text(&format!("(shape {name})"));
                doc.append(back, shape.expect("valid by construction"));
            }
        }
    }
    inherit(doc, pad, back, "size");
    // The front keeps its offset with the hole.
    let get = |doc: &Doc, n: Option<NodeId>| {
        n.and_then(|n| doc.find(n, "offset"))
            .map_or(Pt::default(), |o| point(doc, o))
    };
    let drill = doc.find(pad, "drill");
    let (front_offset, back_offset) = (get(doc, drill), get(doc, Some(back)));
    if front_offset != back_offset {
        let drill = child(doc, pad, "drill");
        for (parent, p) in [(drill, back_offset), (back, front_offset)] {
            let offset = child(doc, parent, "offset");
            let zero = doc.args(offset).count() == 0;
            if zero {
                for _ in 0..2 {
                    let v = doc.new_atom("0");
                    doc.append(offset, v);
                }
            }
            set_point(doc, offset, p);
        }
    }
    exchange(
        doc,
        pad,
        back,
        &[
            "size",
            "rect_delta",
            "roundrect_rratio",
            "chamfer_ratio",
            "chamfer",
            "options",
            "primitives",
            "thermal_bridge_angle",
            "thermal_bridge_width",
            "thermal_gap",
            "clearance",
            "zone_connect",
        ],
    );
}

/// Writes down a value that `to` takes from `from`.
fn inherit(doc: &mut Doc, from: NodeId, to: NodeId, name: &str) {
    if doc.find(to, name).is_none()
        && let Some(v) = doc.find(from, name)
    {
        let copy = doc.copy(v);
        doc.append(to, copy);
    }
}

/// Swaps the lists with these names between two parents.
fn exchange(doc: &mut Doc, a: NodeId, b: NodeId, names: &[&str]) {
    for name in names {
        let (x, y) = (doc.find(a, name), doc.find(b, name));
        for (n, to, other) in [(x, b, y), (y, a, x)] {
            let Some(n) = n else { continue };
            // Copies, so that each can stand where the other was.
            let copy = doc.copy(n);
            match other {
                Some(o) => doc.insert_after(o, copy),
                None => doc.append(to, copy),
            }
        }
        for (n, from) in [(x, a), (y, b)] {
            if let Some(n) = n {
                doc.remove(from, n);
            }
        }
    }
}

// ---- values --------------------------------------------------------------------------------

/// Puts the lists in `list` in this order. Anything else in it comes first.
fn reorder(doc: &mut Doc, list: NodeId, order: &[NodeId]) {
    doc.remove_where(list, |_, c| order.contains(&c));
    let mut last = doc.children(list).last();
    for &c in order {
        match last {
            Some(l) => doc.insert_after(l, c),
            None => doc.append(list, c),
        }
        last = Some(c);
    }
}

fn children(doc: &Doc, n: NodeId) -> Vec<NodeId> {
    doc.args(n).collect()
}

/// Finds a list, or adds an empty one.
fn child(doc: &mut Doc, n: NodeId, name: &str) -> NodeId {
    doc.find(n, name).unwrap_or_else(|| {
        let head = doc.new_atom(name);
        let list = doc.new_list(&[head]);
        doc.append(n, list);
        list
    })
}

fn yes(doc: &Doc, n: NodeId, name: &str) -> bool {
    doc.find(n, name)
        .is_some_and(|c| !doc.arg(c, 0).is_some_and(|a| doc.raw(a) == "no"))
}

fn point(doc: &Doc, n: NodeId) -> Pt {
    let get = |i| {
        doc.arg(n, i)
            .and_then(|a| parse_mm(doc.raw(a)))
            .unwrap_or(0)
    };
    pt(get(0), get(1))
}

/// Writes a point. A value that stays the same keeps its spelling.
fn set_point(doc: &mut Doc, n: NodeId, p: Pt) {
    for (i, v) in [p.x, p.y].into_iter().enumerate() {
        if let Some(a) = doc.arg(n, i)
            && parse_mm(doc.raw(a)).is_some_and(|old| old != v)
        {
            doc.set_atom(a, &format_mm(v));
        }
    }
}

fn set_atom(doc: &mut Doc, a: NodeId, value: &str) {
    if doc.raw(a) != value {
        doc.set_atom(a, value);
    }
}

fn degrees(doc: &Doc, a: Option<NodeId>) -> Option<Angle> {
    doc.raw(a?).parse().ok().map(Angle)
}

fn number(doc: &Doc, n: NodeId, name: &str) -> Angle {
    let value = doc.find(n, name).and_then(|c| degrees(doc, doc.arg(c, 0)));
    value.unwrap_or_default()
}

fn set_number(doc: &mut Doc, n: NodeId, name: &str, value: Angle) {
    let list = child(doc, n, name);
    match doc.arg(list, 0) {
        Some(a) => set_atom(doc, a, &format_angle(value)),
        None => {
            let a = doc.new_atom(&format_angle(value));
            doc.append(list, a);
        }
    }
}

fn at_angle(doc: &Doc, at: NodeId) -> Angle {
    degrees(doc, doc.arg(at, 2)).unwrap_or_default()
}

fn set_at_angle(doc: &mut Doc, at: NodeId, value: Angle) {
    let value = format_angle(value);
    if let Some(a) = doc.arg(at, 2)
        && degrees(doc, Some(a)).is_some()
    {
        return set_atom(doc, a, &value);
    }
    if value != "0"
        && let Some(y) = doc.arg(at, 1)
    {
        let a = doc.new_atom(&value);
        doc.insert_after(y, a);
    }
}
