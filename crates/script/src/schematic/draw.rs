//! Wires, labels and texts.

use super::part::{one_or_list, spread};
use super::*;
use ecad_edit::values::quoted;
use ecad_geom::{HAlign, format_mm};
use ecad_schematic::{Drawing, DrawingKind, Label, Note, escape_net_name};

/// A text on a sheet. Other drawings are no notes.
pub(super) fn note(d: &Drawing) -> Option<&Note> {
    match &d.kind {
        DrawingKind::Note(n) => Some(n),
        _ => None,
    }
}

pub(super) fn xy(p: Pt) -> String {
    format!("{} {}", format_mm(p.x), format_mm(p.y))
}

/// The quarters that a text stands at which reads away from a point: right, up, left and down.
fn reading(out: Pt) -> u32 {
    match (out.x.signum(), out.y.signum()) {
        (-1, _) => 2,
        (0, -1) => 1,
        (0, 1) => 3,
        _ => 0,
    }
}

fn quarters_of(vertical: bool, align: HAlign) -> u32 {
    u32::from(vertical) + if align == HAlign::Right { 2 } else { 0 }
}

/// How the file says it: the angle, and the side that the text starts on.
fn stance(quarters: u32) -> (u32, &'static str) {
    (quarters * 90, if quarters < 2 { "left" } else { "right" })
}

impl SheetWorld<'_, '_> {
    pub(super) fn draw_words(&mut self, mut c: Call) -> Result<Datum, Refusal> {
        let sheet = self.here()?;
        match c.word() {
            "wire" => self.new_wire(sheet, std::mem::take(&mut c.rest)),
            "label" => self.new_label(sheet, c),
            "labels" => {
                let pattern = c.text("pattern");
                let page = self.edit.design().page(sheet);
                let fit = |l: &&Label| pattern.as_ref().is_none_or(|p| fits(p, &unescape(&l.text)));
                let all = page.labels.iter().filter(fit).map(|l| (sheet, l.node)).collect();
                Ok(self.items(LABEL, all))
            }
            "texts" => {
                let page = self.edit.design().page(sheet);
                let notes = page.drawings.iter().filter(|d| note(d).is_some());
                let all = notes.map(|d| (sheet, d.node)).collect();
                Ok(self.items(NOTE, all))
            }
            "nc" => {
                let mut pins = Vec::new();
                std::mem::take(&mut c.rest).into_iter().for_each(|d| flatten(d, &mut pins));
                for d in pins {
                    let Datum::Thing(t) = d else {
                        return refuse("this is not a pin", "give pins, nc(u.pin(3),u.pin(4))");
                    };
                    let p = self.pin(t)?;
                    let page = self.design().page(p.sheet);
                    if page.no_connects.iter().all(|m| m.at != p.at) {
                        self.cross(&p)?;
                    }
                }
                Ok(Datum::None)
            }
            _ => {
                let words = c.text("text").unwrap_or_default();
                let Some(at) = self.point(&mut c, sheet, None)? else {
                    return refuse("a text needs a place", c.usage());
                };
                let size = c.num("size").unwrap_or(1.0);
                if !(0.1..=100.0).contains(&size) {
                    return refuse("letters cannot have this size", "give their height in steps, 1 is usual");
                }
                let size = format_mm(ecad_geom::round(size * STEP as f64));
                let (angle, side) = stance(self.quarters(&mut c)?.unwrap_or(0));
                let new = format!(
                    "(text {} (at {} {angle}) (effects (font (size {size} {size})) (justify {side} bottom)))",
                    quoted(&words),
                    xy(at)
                );
                let node = self.put(sheet, &new)?;
                Ok(self.item(NOTE, sheet, node))
            }
        }
    }

    fn put(&mut self, sheet: usize, new: &str) -> Result<NodeId, Refusal> {
        let page = self.edit.design().sheets[sheet].page;
        let node = self.change(page).add(new).map_err(failed)?;
        self.design();
        Ok(node)
    }

    fn quarters(&mut self, c: &mut Call) -> Result<Option<u32>, Refusal> {
        let Some(deg) = c.num("rot") else { return Ok(None) };
        let q = deg.rem_euclid(360.0) / 90.0;
        if q.fract() != 0.0 {
            return refuse(format!("a text cannot stand at {} degrees", short(deg)), "use 0, 90, 180 or 270");
        }
        Ok(Some(q as u32))
    }

    // ---- wires -----------------------------------------------------------------------------

    fn new_wire(&mut self, sheet: usize, points: Vec<Datum>) -> Result<Datum, Refusal> {
        let mut all = Vec::new();
        points.into_iter().for_each(|d| spread(d, &mut all));
        if all.len() < 2 {
            return refuse(
                "a wire needs two ends",
                "wire(a.pin(1),b.pin(2)), with points between them if you like",
            );
        }
        let page = self.edit.design().sheets[sheet].page;
        let mut nodes = Vec::new();
        for w in all.windows(2) {
            let [a, b] = [self.spot(&w[0], sheet)?, self.spot(&w[1], sheet)?];
            let design = self.design();
            let Some(way) = way::find(design, sheet, a, b) else {
                let grid = self.grid(sheet);
                return refuse(
                    format!("there is no free way from {} to {}", grid.shown(a.0), grid.shown(b.0)),
                    "give points on the way, or a label with the same name at both ends",
                );
            };
            nodes.extend(self.change(page).add_wire(&way, false).map_err(failed)?);
            self.untidy.insert(page);
        }
        self.design();
        Ok(self.items(WIRE, nodes.into_iter().map(|n| (sheet, n)).collect()))
    }

    pub(super) fn of_wire(&mut self, t: Thing, c: &Call) -> Result<Datum, Refusal> {
        let (sheet, node) = self.place_of(t)?;
        let page = self.edit.design().page(sheet);
        let Some(i) = page.lines.iter().position(|l| l.node == node) else { return gone() };
        let (from, to) = (page.lines[i].from, page.lines[i].to);
        let grid = self.grid(sheet);
        Ok(match c.word() {
            "ends" => list([grid.datum(from), grid.datum(to)]),
            _ => self.net_at(t)?,
        })
    }

    /// The net of a wire or a label.
    fn net_at(&mut self, t: Thing) -> Result<Datum, Refusal> {
        // Wires can become one with others.
        self.joined()?;
        let (sheet, node) = self.place_of(t)?;
        let page = self.edit.design().page(sheet);
        let line = page.lines.iter().position(|l| l.node == node).map(|i| Item::Line(i as u32));
        let label = || page.labels.iter().position(|l| l.node == node).map(|i| Item::Label(i as u32));
        let Some(item) = line.or_else(label) else { return gone() };
        match self.joined()?.of.get(&(sheet, item)).copied() {
            Some(n) => Ok(self.net_things(vec![n])),
            None => refuse("this is on no net", "connect it to a pin or a label"),
        }
    }

    pub(super) fn show_wire(&mut self, t: Thing, full: bool) -> Result<String, Refusal> {
        let (sheet, node) = self.place_of(t)?;
        let page = self.edit.design().page(sheet);
        let Some(l) = page.lines.iter().find(|l| l.node == node) else { return gone() };
        let grid = self.grid(sheet);
        let kind = if l.is_bus { "bus" } else { "wire" };
        let name = format!("{kind} {} to {}", grid.shown(l.from), grid.shown(l.to));
        if !full {
            return Ok(name);
        }
        let net = self.net_at(t).ok().map(|d| self.shown(d)).unwrap_or("-".to_owned());
        Ok(format!("{name}, net {net}"))
    }

    fn shown(&mut self, d: Datum) -> String {
        match d {
            Datum::Thing(t) => self.show(t, false),
            _ => String::new(),
        }
    }

    // ---- labels ----------------------------------------------------------------------------

    fn new_label(&mut self, sheet: usize, mut c: Call) -> Result<Datum, Refusal> {
        let name = c.text("name").unwrap_or_default();
        if name.trim().is_empty() {
            return refuse("a label needs a name", c.usage());
        }
        let kind = c.text("kind").unwrap_or("local".to_owned());
        let (head, shape, bottom) = match kind.as_str() {
            "local" => ("label", "", " bottom"),
            "global" => ("global_label", " (shape input)", ""),
            "hier" => ("hierarchical_label", " (shape input)", ""),
            _ => {
                return refuse(
                    format!("there is no label of the kind {kind}"),
                    "use \"local\", \"global\" or \"hier\"",
                );
            }
        };
        let turned = self.quarters(&mut c)?;
        let mut places = Vec::new();
        std::mem::take(&mut c.rest).into_iter().for_each(|d| spread(d, &mut places));
        if places.is_empty() {
            return refuse("a label needs a place", "give pins or points, label(\"SDA\",u.pin(3),j.pin(1))");
        }
        let mut nodes = Vec::new();
        for d in &places {
            let (at, out) = self.spot(d, sheet)?;
            let (angle, side) = stance(turned.unwrap_or(out.map_or(0, reading)));
            let new = format!(
                "({head} {}{shape} (at {} {angle}) (effects (font (size 1.27 1.27)) (justify {side}{bottom})))",
                quoted(&escape_net_name(name.trim())),
                xy(at)
            );
            nodes.push((sheet, self.put(sheet, &new)?));
            let page = self.edit.design().sheets[sheet].page;
            self.untidy.insert(page);
        }
        Ok(one_or_list(self.items(LABEL, nodes)))
    }

    pub(super) fn of_label(&mut self, t: Thing, mut c: Call) -> Result<Datum, Refusal> {
        let bare = c.is_bare();
        let (sheet, node) = self.place_of(t)?;
        let design = self.edit.design();
        let (page, content) = (design.sheets[sheet].page, design.page(sheet));
        let Some(l) = content.labels.iter().find(|l| l.node == node) else { return gone() };
        let at = l.at;
        Ok(match c.word() {
            "text" if bare => text(unescape(&l.text)),
            "kind" => text(label_kind(l.kind)),
            "at" if bare => self.grid(sheet).datum(at),
            "rot" => Datum::Num(f64::from(quarters_of(l.vertical, l.style.h_align)) * 90.0),
            "net" => self.net_at(t)?,
            "text" => {
                let to = escape_net_name(c.text("to").unwrap_or_default().trim());
                self.change(page).set_text(node, &to).map_err(failed)?;
                Datum::Thing(t)
            }
            _ => {
                let to = self.point(&mut c, sheet, Some(at))?.unwrap_or(at);
                self.slide(t, to - at)?
            }
        })
    }

    pub(super) fn show_label(&mut self, t: Thing, full: bool) -> Result<String, Refusal> {
        let (sheet, node) = self.place_of(t)?;
        let page = self.edit.design().page(sheet);
        let Some(l) = page.labels.iter().find(|l| l.node == node) else { return gone() };
        let name = format!("\"{}\"", unescape(&l.text));
        if !full {
            return Ok(name);
        }
        let (kind, at) = (label_kind(l.kind), self.grid(sheet).shown(l.at));
        let net = self.net_at(t).ok().map(|d| self.shown(d)).unwrap_or("-".to_owned());
        Ok(format!("{kind} label {name} at {at}, net {net}"))
    }

    // ---- texts -----------------------------------------------------------------------------

    pub(super) fn of_note(&mut self, t: Thing, mut c: Call) -> Result<Datum, Refusal> {
        let bare = c.is_bare();
        let (sheet, node) = self.place_of(t)?;
        let design = self.edit.design();
        let (page, content) = (design.sheets[sheet].page, design.page(sheet));
        let Some(n) = content.drawings.iter().find(|d| d.node == node).and_then(note) else { return gone() };
        let at = n.at;
        Ok(match c.word() {
            "text" if bare => text(&n.text),
            "at" if bare => self.grid(sheet).datum(at),
            "rot" => Datum::Num(f64::from(quarters_of(n.vertical, n.style.h_align)) * 90.0),
            "text" => {
                let to = c.text("to").unwrap_or_default();
                self.change(page).set_text(node, &to).map_err(failed)?;
                Datum::Thing(t)
            }
            _ => {
                let to = self.point(&mut c, sheet, Some(at))?.unwrap_or(at);
                self.slide(t, to - at)?
            }
        })
    }

    pub(super) fn show_note(&mut self, t: Thing, full: bool) -> Result<String, Refusal> {
        let (sheet, node) = self.place_of(t)?;
        let page = self.edit.design().page(sheet);
        let Some(n) = page.drawings.iter().find(|d| d.node == node).and_then(note) else { return gone() };
        let words = format!("\"{}\"", n.text);
        Ok(if full { format!("text {words} at {}", self.grid(sheet).shown(n.at)) } else { words })
    }
}
