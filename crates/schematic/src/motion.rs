//! Moves, turns and mirrors items by changing the coordinates in the file's tree. The rules are
//! those of the `Rotate`, `MirrorHorizontally` and `MirrorVertically` functions of KiCad's items.

use crate::edit::{Edit, field_name};
use crate::model::*;
use ecad_edit::EditError;
use ecad_edit::values::*;
use ecad_geom::{Angle, HAlign, Pt, format_mm, parse_mm, pt};
use ecad_sexpr::{Doc, NodeId};

/// A turn around a point, or a shift.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Motion {
    turn: Turn,
    /// Where the origin goes.
    shift: Pt,
}

impl Motion {
    pub fn slide(by: Pt) -> Motion {
        Motion { turn: Turn::NONE, shift: by }
    }

    pub fn turn(about: Pt, turn: Turn) -> Motion {
        Motion { turn, shift: about - turn.apply(about) }
    }

    pub fn point(&self, p: Pt) -> Pt {
        self.turn.apply(p) + self.shift
    }
}

const POINTS: [&str; 7] = ["start", "mid", "end", "center", "at", "xy", "iref"];

const RIGHT: Pt = pt(1, 0);
const UP: Pt = pt(0, -1);

/// Which way a text goes from its anchor. Texts are only ever read from the left or from below.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Flow {
    upward: bool,
    /// 1 if it starts at the anchor, -1 if it ends there, 0 if the anchor is its middle.
    side: i32,
}

impl Flow {
    fn way(self) -> Pt {
        let d = if self.upward { UP } else { RIGHT };
        pt(d.x * self.side, d.y * self.side)
    }

    /// As it is once the direction it goes in is turned.
    fn turned(self, turn: Turn) -> Flow {
        let axis = turn.apply(if self.upward { UP } else { RIGHT });
        let upward = axis.x == 0;
        let same = axis == if upward { UP } else { RIGHT };
        Flow { upward, side: if same { self.side } else { -self.side } }
    }
}

/// Counterclockwise from the right, in degrees.
fn degrees_of(way: Pt) -> i32 {
    match (way.x.signum(), way.y.signum()) {
        (0, -1) => 90,
        (-1, 0) => 180,
        (0, 1) => 270,
        _ => 0,
    }
}

fn way_of(degrees: i32) -> Pt {
    Turn::new(degrees, None).apply(RIGHT)
}

/// Files before this version say `(fields_autoplaced)` without `yes`.
const PLACED_YES: u32 = 20231120;

impl Edit<'_> {
    fn doc(&mut self) -> &mut Doc {
        &mut self.page.doc
    }

    pub(crate) fn move_item(&mut self, n: NodeId, m: &Motion) -> Result<(), EditError> {
        let head = self.doc().head(n).unwrap_or("").to_owned();
        let moves_only = m.turn == Turn::NONE;
        match head.as_str() {
            "symbol" => self.move_symbol(n, m),
            "sheet" => self.move_sheet(n, m),
            "label" | "global_label" | "hierarchical_label" if !moves_only => {
                self.turn_label(n, m, Turn::NONE)
            }
            // Its text is a flag that stands up from where a label would lie.
            "directive_label" | "netclass_flag" if !moves_only => {
                self.turn_label(n, m, Turn::new(90, None))
            }
            "text" if !moves_only => {
                self.move_points(n, m);
                let doc = self.doc();
                let flow = flow(doc, n, 1);
                write_flow(doc, n, flow, flow.turned(m.turn), false);
            }
            "text_box" => self.move_box(n, m),
            "table" => self.move_table(n, m),
            "image" if !moves_only => {
                return Err(EditError::Unsupported(n, "pictures cannot be turned yet"));
            }
            "bus_entry" => {
                self.move_points(n, m);
                let doc = self.doc();
                if let Some(size) = doc.find(n, "size") {
                    let new = m.turn.apply(point(doc, size));
                    set_point(doc, size, new);
                }
            }
            _ => {
                self.move_points(n, m);
                self.turn_ellipse(n, m.turn);
            }
        }
        Ok(())
    }

    /// Changes every point in `n`, except those of fields and texts' looks.
    fn move_points(&mut self, n: NodeId, m: &Motion) {
        let doc = self.doc();
        let mut stack = vec![n];
        while let Some(n) = stack.pop() {
            for c in children(doc, n) {
                match doc.head(c) {
                    Some(h) if POINTS.contains(&h) => {
                        let p = m.point(point(doc, c));
                        set_point(doc, c, p);
                    }
                    Some("effects" | "instances") => {}
                    _ => stack.push(c),
                }
            }
        }
    }

    fn move_symbol(&mut self, n: NodeId, m: &Motion) {
        // The fields are stored where they are on the page, but turned relative to the symbol.
        self.move_points(n, m);
        if m.turn == Turn::NONE {
            return;
        }
        let doc = self.doc();
        let (angle, mirror) = symbol_turn(doc, n).then(m.turn).parts();
        if let Some(at) = doc.find(n, "at") {
            set_at_angle(doc, at, Angle(angle as f64));
        }
        let new = match mirror {
            Some(Mirror::UpsideDown) => "x",
            Some(Mirror::LeftRight) => "y",
            None => return doc.remove_where(n, |doc, c| doc.head(c) == Some("mirror")),
        };
        match doc.find(n, "mirror").and_then(|m| doc.arg(m, 0)) {
            Some(a) => set_atom(doc, a, new),
            None => {
                let (head, way) = (doc.new_atom("mirror"), doc.new_atom(new));
                let mirror = doc.new_list(&[head, way]);
                match doc.find(n, "at") {
                    Some(at) => doc.insert_after(at, mirror),
                    None => doc.append(n, mirror),
                }
            }
        }
    }

    fn turn_label(&mut self, n: NodeId, m: &Motion, stands: Turn) {
        self.move_points(n, m);
        let doc = self.doc();
        let turn = stands.then(m.turn).then(stands.back());
        let old = flow(doc, n, 1);
        let new = old.turned(turn);
        write_flow(doc, n, old, new, true);
        let placed = yes(doc, n, "fields_autoplaced");
        let Some(anchor) = doc.find(n, "at").map(|at| point(doc, at)) else { return };
        for field in doc.find_all(n, "property").collect::<Vec<_>>() {
            let old = flow(doc, field, 0);
            write_flow(doc, field, old, old.turned(m.turn), false);
            // Fields that KiCad placed stay below the label, or to the right of one that goes up.
            let refs = field_name(doc, field).is_some_and(|a| {
                matches!(&*doc.text(a), "Intersheetrefs" | "Intersheet References")
            });
            if placed
                && !refs
                && let Some(at) = doc.find(field, "at")
            {
                let p = point(doc, at) - anchor;
                let p = if new.upward { pt(p.x.abs(), p.y) } else { pt(p.x, p.y.abs()) };
                set_point(doc, at, anchor + p);
            }
        }
    }

    fn move_box(&mut self, n: NodeId, m: &Motion) {
        let doc = self.doc();
        let corner = doc.find(n, "at").or_else(|| doc.find(n, "start"));
        let Some(corner) = corner else { return };
        let a = point(doc, corner);
        let size = doc.find(n, "size");
        let other = doc.find(n, "end");
        let b = size.map(|s| a + point(doc, s)).or(other.map(|e| point(doc, e))).unwrap_or(a);
        let (min, max) = in_order(m.point(a), m.point(b));
        set_point(doc, corner, min);
        if let Some(size) = size {
            set_point(doc, size, max - min);
        }
        if let Some(end) = other {
            set_point(doc, end, max);
        }
        if m.turn == Turn::NONE {
            return;
        }
        // The text stays in the corner of the box that it was in.
        let old = flow(doc, n, 0);
        let new = old.turned(m.turn);
        let (_, down) = justify(doc, n);
        let below = |upward: bool| if upward { RIGHT } else { pt(0, 1) };
        let flipped = m.turn.apply(below(old.upward)) != below(new.upward);
        write_flow(doc, n, old, new, false);
        if flipped && down != 0 {
            let (side, _) = justify(doc, n);
            set_justify(doc, n, side, -down);
        }
    }

    fn move_sheet(&mut self, n: NodeId, m: &Motion) {
        if m.turn == Turn::NONE {
            return self.move_points(n, m);
        }
        let doc = self.doc();
        let (Some(at), Some(size)) = (doc.find(n, "at"), doc.find(n, "size")) else { return };
        let (old, extent) = (point(doc, at), point(doc, size));
        let (min, max) = in_order(m.point(old), m.point(old + extent));
        set_point(doc, at, min);
        set_point(doc, size, max - min);
        for pin in doc.find_all(n, "pin").collect::<Vec<_>>() {
            if let Some(at) = doc.find(pin, "at") {
                let out = m.turn.apply(way_of(at_angle(doc, at).0.round() as i32));
                let p = m.point(point(doc, at));
                set_point(doc, at, p);
                face(doc, pin, out);
            }
        }
        for field in doc.find_all(n, "property").collect::<Vec<_>>() {
            if let Some(at) = doc.find(field, "at") {
                let p = point(doc, at) + min - old;
                set_point(doc, at, p);
            }
        }
        if yes(doc, n, "fields_autoplaced") {
            place_sheet_fields(doc, n, min, max - min);
        }
    }

    /// Tables stay readable: they turn between lying and standing, and never go upside down.
    fn move_table(&mut self, n: NodeId, m: &Motion) {
        if m.turn == Turn::NONE {
            return self.move_points(n, m);
        }
        let doc = self.doc();
        let cells: Vec<NodeId> = doc
            .find(n, "cells")
            .map_or(Vec::new(), |c| children(doc, c))
            .into_iter()
            .filter(|&c| doc.find(c, "at").is_some() && doc.find(c, "size").is_some())
            .collect();
        let place = |doc: &Doc, c: NodeId| {
            let (at, size) = (doc.find(c, "at")?, doc.find(c, "size")?);
            Some((at, size, point(doc, at), point(doc, size)))
        };
        let mut bounds: Option<(Pt, Pt)> = None;
        for (.., p, size) in cells.iter().filter_map(|&c| place(doc, c)) {
            let (a, b) = in_order(p, p + size);
            bounds = Some(bounds.map_or((a, b), |(min, max)| {
                (pt(min.x.min(a.x), min.y.min(a.y)), pt(max.x.max(b.x), max.y.max(b.y)))
            }));
        }
        let Some((min, _)) = bounds else { return };
        let (first, last) =
            bounds.map(|(a, b)| in_order(m.point(a), m.point(b))).unwrap_or_default();
        let quarter = m.turn.x.0 == 0;
        let upward = cells.first().is_some_and(|&c| flow(doc, c, 0).upward);
        let turn = match (quarter, upward) {
            (false, _) => Turn::NONE,
            (true, false) => Turn::new(90, None),
            (true, true) => Turn::new(270, None),
        };
        // Turns the table around its corner, then puts it where its box should be.
        let extent = last - first;
        let own = Motion::turn(min, turn);
        let old_extent = if quarter { pt(extent.y, extent.x) } else { extent };
        let (now, _) = in_order(own.point(min), own.point(min + old_extent));
        let own = Motion { turn, shift: own.shift + first - now };
        for c in cells {
            let Some((at, size, p, extent)) = place(doc, c) else { continue };
            set_point(doc, at, own.point(p));
            set_point(doc, size, turn.apply(extent));
            if quarter {
                set_at_angle(doc, at, Angle(if upward { 0.0 } else { 90.0 }));
            }
        }
    }

    fn turn_ellipse(&mut self, n: NodeId, turn: Turn) {
        let doc = self.doc();
        if turn == Turn::NONE || doc.find(n, "major_radius").is_none() {
            return;
        }
        // The angles of ellipses count clockwise. A mirrored one is flipped, then turned.
        let old = number(doc, n, "rotation_angle");
        let flip = turn.is_mirrored();
        let rest = if flip { Turn::new(0, Some(Mirror::UpsideDown)).then(turn) } else { turn };
        let by = Angle(rest.parts().0 as f64);
        set_number(doc, n, "rotation_angle", half(if flip { -old } else { old } - by));
        if flip && doc.find(n, "start_angle").is_some() {
            let (from, to) = (number(doc, n, "start_angle"), number(doc, n, "end_angle"));
            set_number(doc, n, "start_angle", -to);
            set_number(doc, n, "end_angle", -from);
        }
    }

    // ---- parts of others -------------------------------------------------------------------

    /// Moves a field or a sheet pin by itself.
    pub(crate) fn move_part(
        &mut self,
        n: NodeId,
        owner: NodeId,
        m: &Motion,
    ) -> Result<(), EditError> {
        if self.doc().head(n) == Some("pin") {
            return self.move_sheet_pin(n, owner, m);
        }
        self.move_points(n, m);
        let doc = self.doc();
        if m.turn != Turn::NONE {
            let own = match doc.head(owner) {
                Some("symbol") => symbol_turn(doc, owner),
                _ => Turn::NONE,
            };
            let old = flow(doc, n, 0);
            let new = old.turned(own.then(m.turn).then(own.back()));
            write_flow(doc, n, old, new, false);
        }
        // From now on this place is the user's choice.
        doc.remove_where(owner, |doc, c| doc.head(c) == Some("fields_autoplaced"));
        Ok(())
    }

    /// Pins stay on the edge of their sheet.
    fn move_sheet_pin(&mut self, n: NodeId, sheet: NodeId, m: &Motion) -> Result<(), EditError> {
        let Some((out, p)) = self.on_edge(n, sheet, m) else {
            return Err(EditError::NotAnItem(n));
        };
        let doc = self.doc();
        if let Some(at) = doc.find(n, "at") {
            set_point(doc, at, p);
            if degrees_of(out) != at_angle(doc, at).0.round() as i32 {
                face(doc, n, out);
            }
        }
        Ok(())
    }

    /// Puts a field of a symbol at a place on the page. `vertical` and `h_align` are as in
    /// [`Field`], before the turn of the symbol.
    pub fn put_field(
        &mut self,
        field: NodeId,
        to: Pt,
        vertical: bool,
        h_align: HAlign,
    ) -> Result<(), EditError> {
        let doc = &mut self.page.doc;
        let Some(at) = doc.find(field, "at").filter(|_| doc.head(field) == Some("property")) else {
            return Err(EditError::NotAnItem(field));
        };
        set_point(doc, at, to);
        set_at_angle(doc, at, Angle(if vertical { 90.0 } else { 0.0 }));
        let side = match h_align {
            HAlign::Left => 1,
            HAlign::Center => 0,
            HAlign::Right => -1,
        };
        set_justify(doc, field, side, 0);
        Ok(())
    }

    /// Notes in the file that the fields of this symbol are where the program put them, so that
    /// they are placed again when the symbol turns.
    pub fn mark_fields_placed(&mut self, symbol: NodeId) -> Result<(), EditError> {
        let bare = self.page.version < PLACED_YES;
        let doc = &mut self.page.doc;
        if doc.find(symbol, "fields_autoplaced").is_some() {
            return Ok(());
        }
        let text = if bare { "(fields_autoplaced)" } else { "(fields_autoplaced yes)" };
        let mark = doc.new_from_text(text)?;
        let before = ["dnp", "in_pos_files", "on_board", "in_bom", "unit", "at"];
        match before.iter().find_map(|h| doc.find(symbol, h)) {
            Some(before) => doc.insert_after(before, mark),
            None => doc.append(symbol, mark),
        }
        Ok(())
    }

    pub(crate) fn pin_target(&self, n: NodeId, sheet: NodeId, by: Pt) -> Option<Pt> {
        self.on_edge(n, sheet, &Motion::slide(by)).map(|(_, p)| p)
    }

    /// The place on the edge of the sheet that is nearest to where a pin goes, and the way out.
    fn on_edge(&self, n: NodeId, sheet: NodeId, m: &Motion) -> Option<(Pt, Pt)> {
        let doc = &self.page.doc;
        let (at, corner, size) =
            (doc.find(n, "at")?, doc.find(sheet, "at")?, doc.find(sheet, "size")?);
        let (min, max) = {
            let a = point(doc, corner);
            in_order(a, a + point(doc, size))
        };
        let p = m.point(point(doc, at));
        let inside = pt(p.x.clamp(min.x, max.x), p.y.clamp(min.y, max.y));
        let edges = [
            (way_of(180), pt(min.x, inside.y)),
            (way_of(0), pt(max.x, inside.y)),
            (way_of(90), pt(inside.x, min.y)),
            (way_of(270), pt(inside.x, max.y)),
        ];
        // At a corner the pin stays on the side it is on.
        let old = way_of(at_angle(doc, at).0.round() as i32);
        edges.into_iter().min_by_key(|(out, e)| (e.distance_sq(p), *out != old))
    }
}

// ---- texts -------------------------------------------------------------------------------------

fn symbol_turn(doc: &Doc, n: NodeId) -> Turn {
    let angle = doc.find(n, "at").map_or(0, |at| at_angle(doc, at).0.round() as i32);
    let mirror = doc.find(n, "mirror").and_then(|m| doc.arg(m, 0));
    let mirror = mirror.and_then(|a| match doc.raw(a) {
        "x" => Some(Mirror::UpsideDown),
        "y" => Some(Mirror::LeftRight),
        _ => None,
    });
    Turn::new(angle, mirror)
}

/// Which side of the anchor the text starts at (1 for its left end), and 1 if it is below.
fn justify(doc: &Doc, n: NodeId) -> (i32, i32) {
    let mut found = (0, 0);
    let list = doc.find(n, "effects").and_then(|e| doc.find(e, "justify"));
    for a in list.into_iter().flat_map(|j| doc.args(j)) {
        match doc.raw(a) {
            "left" => found.0 = 1,
            "right" => found.0 = -1,
            "top" => found.1 = 1,
            "bottom" => found.1 = -1,
            _ => {}
        }
    }
    found
}

fn set_justify(doc: &mut Doc, n: NodeId, side: i32, down: i32) {
    if justify(doc, n) == (side, down) {
        return;
    }
    let effects = doc.find(n, "effects").unwrap_or_else(|| {
        let effects = doc.new_from_text("(effects (font (size 1.27 1.27)))");
        let effects = effects.expect("valid by construction");
        doc.append(n, effects);
        effects
    });
    let old = doc.find(effects, "justify");
    let mut words = vec!["justify"];
    words.extend((side != 0).then_some(if side > 0 { "left" } else { "right" }));
    words.extend((down != 0).then_some(if down > 0 { "top" } else { "bottom" }));
    let mirrored = old.is_some_and(|j| doc.args(j).any(|a| doc.raw(a) == "mirror"));
    words.extend(mirrored.then_some("mirror"));
    if words.len() > 1 {
        let words: Vec<NodeId> = words.into_iter().map(|w| doc.new_atom(w)).collect();
        let new = doc.new_list(&words);
        match old.or_else(|| doc.find(effects, "font")) {
            Some(before) => doc.insert_after(before, new),
            None => doc.append(effects, new),
        }
    }
    if let Some(old) = old {
        doc.remove(effects, old);
    }
}

/// `side` is what counts if the file says nothing about it.
fn flow(doc: &Doc, n: NodeId, side: i32) -> Flow {
    let angle = doc.find(n, "at").map_or(0.0, |at| at_angle(doc, at).0);
    let labelled = matches!(
        doc.head(n),
        Some("label" | "global_label" | "hierarchical_label" | "directive_label" | "netclass_flag")
    );
    let given = justify(doc, n).0;
    let side = if labelled && given == 0 { side } else { given };
    Flow { upward: (angle.round() as i32).rem_euclid(180) == 90, side }
}

/// The angle of a label says which way it goes, that of other texts only how it is read.
fn write_flow(doc: &mut Doc, n: NodeId, old: Flow, new: Flow, label: bool) {
    if old == new {
        return;
    }
    let angle = match label {
        true => degrees_of(new.way()),
        false if new.upward => 90,
        false => 0,
    };
    if let Some(at) = doc.find(n, "at") {
        set_at_angle(doc, at, Angle(angle as f64));
    }
    let down = justify(doc, n).1;
    set_justify(doc, n, new.side, down);
}

// ---- sheets ------------------------------------------------------------------------------------

/// Makes a sheet pin point out of its sheet this way. Its text goes the other way.
fn face(doc: &mut Doc, pin: NodeId, out: Pt) {
    let Some(at) = doc.find(pin, "at") else { return };
    set_at_angle(doc, at, Angle(degrees_of(out) as f64));
    let side = if out == way_of(0) || out == way_of(90) { -1 } else { 1 };
    let down = justify(doc, pin).1;
    set_justify(doc, pin, side, down);
}

/// The name above the sheet and the file below, or left and right if all pins are above and
/// below.
fn place_sheet_fields(doc: &mut Doc, n: NodeId, at: Pt, size: Pt) {
    let pins: Vec<i32> = doc
        .find_all(n, "pin")
        .filter_map(|p| Some(at_angle(doc, doc.find(p, "at")?).0.round() as i32))
        .collect();
    let upward = !pins.is_empty() && pins.iter().all(|a| a.rem_euclid(180) == 90);
    let length = |doc: &Doc, n: NodeId| doc.arg(n, 0).and_then(|a| parse_mm(doc.raw(a)));
    let pen = doc.find(n, "stroke").and_then(|s| length(doc, doc.find(s, "width")?));
    let pen = pen.filter(|&w| w > 0).unwrap_or(152_400);
    for field in doc.find_all(n, "property").collect::<Vec<_>>() {
        let name = field_name(doc, field).map(|a| doc.text(a).into_owned());
        let (above, share) = match name.as_deref() {
            Some("Sheetname" | "Sheet name") => (true, 0.5),
            Some("Sheetfile" | "Sheet file") => (false, 0.4),
            _ => continue,
        };
        let font = doc.find(field, "effects").and_then(|e| doc.find(e, "font"));
        let font = font
            .and_then(|f| doc.find(f, "size"))
            .map_or(pt(1_270_000, 1_270_000), |s| point(doc, s));
        // In steps of 100 nm.
        let margin = pen / 200 + 4 + (font.x.max(font.y) as f64 / 100.0 * share).round() as i32;
        let margin = margin * 100;
        let p = at
            + match (upward, above) {
                (false, true) => pt(0, -margin),
                (false, false) => pt(0, size.y + margin),
                (true, true) => pt(-margin, size.y),
                (true, false) => pt(size.x + margin, size.y),
            };
        if let Some(at) = doc.find(field, "at") {
            set_point(doc, at, p);
            set_at_angle(doc, at, Angle(if upward { 90.0 } else { 0.0 }));
        }
        set_justify(doc, field, 1, if above { -1 } else { 1 });
    }
}

fn in_order(a: Pt, b: Pt) -> (Pt, Pt) {
    (pt(a.x.min(b.x), a.y.min(b.y)), pt(a.x.max(b.x), a.y.max(b.y)))
}

/// The two ends of a wire.
pub(crate) fn set_ends(doc: &mut Doc, wire: NodeId, from: Pt, to: Pt) {
    if let Some(pts) = doc.find(wire, "pts") {
        for (xy, p) in children(doc, pts).into_iter().zip([from, to]) {
            // Points are compared as they are read, so what did not move keeps its digits.
            if crate::read::on_grid(point(doc, xy)) != p {
                let text = format!("(xy {} {})", format_mm(p.x), format_mm(p.y));
                let new = doc.new_from_text(&text).expect("valid by construction");
                doc.insert_after(xy, new);
                doc.remove(pts, xy);
            }
        }
    }
}
