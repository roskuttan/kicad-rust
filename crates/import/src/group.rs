//! Pages that no file has: those that hold others together, and those in place of one that is
//! missing.

use crate::schematic::{
    Direction, Field, Label, LabelKind, Page, Pen, Sheet, SheetPin, TextStyle, Way, Wire,
};
use ecad_geom::{Nm, Pt, pt};
use ecad_project::bus;
use std::collections::BTreeMap;

/// Steps of pins, wires and names.
const GRID: Nm = 1_270_000;

fn grid(x: i32, y: i32) -> Pt {
    pt(x * GRID, y * GRID)
}

/// Whether the name is one of a bus. Slashes in names are written in braces.
fn is_bus(name: &str) -> bool {
    bus::is_bus(&name.replace("{slash}", "/"))
}

/// One of the pages in a [`Page::group`].
#[derive(Clone, Debug, Default)]
pub struct Member {
    pub page: usize,
    pub name: String,
    /// The names it shares with the others or with what is above.
    pub ports: Vec<(String, Direction)>,
}

impl Page {
    /// An empty page in place of one that is not there, with the names its boxes on `pages` ask
    /// for.
    pub fn stand_in(name: &str, index: usize, pages: &[Page]) -> Page {
        let size = pages.first().map_or(pt(297_000_000, 210_000_000), |p| p.size);
        let mut page = Page { name: name.to_owned(), size, ..Page::default() };
        let boxes = pages.iter().flat_map(|p| &p.sheets).filter(|s| s.page == index);
        for p in boxes.flat_map(|s| &s.pins) {
            if page.labels.iter().any(|l| l.name == p.name) {
                continue;
            }
            let n = page.labels.len() as i32;
            let at = grid(20 + 40 * (n / 60), 10 + n % 60);
            page.labels.push(Label {
                kind: LabelKind::Hierarchical,
                name: p.name.clone(),
                at,
                way: Way::Right,
                direction: p.direction,
                style: p.style.clone(),
            });
            let from = at + Way::Left.point(2 * GRID);
            page.wires.push(Wire { from, to: at, bus: is_bus(&p.name), pen: Pen::default() });
            page.no_connects.push(from);
        }
        page
    }

    /// A page with a box for each member, where equal names are connected. `above` are the names
    /// that lead on to the box for this page.
    pub fn group(name: &str, members: &[Member], above: &BTreeMap<String, Direction>) -> Page {
        let mut page = Page { name: name.to_owned(), ..Page::default() };
        let label = |kind, name: &str, at: Pt, way, direction| Label {
            kind,
            name: name.to_owned(),
            at,
            way,
            direction,
            style: TextStyle::default(),
        };
        let wire = |from: Pt, to: Pt, name: &str| Wire {
            from,
            to,
            bus: is_bus(name),
            pen: Pen::default(),
        };
        let room = |names: &mut dyn Iterator<Item = &String>| {
            let wide = |n: &String| ecad_text::advance(n, TextStyle::default().size) / GRID + 3;
            names.map(wide).max().unwrap_or(0).max(6)
        };
        // What leads on is on the left.
        let long = room(&mut above.keys());
        let left = 10 + long;
        for (i, (name, direction)) in above.iter().enumerate() {
            let (at, end) = (grid(left, 12 + 2 * i as i32), grid(left + long, 12 + 2 * i as i32));
            page.wires.push(wire(at, end, name));
            page.labels.push(label(LabelKind::Hierarchical, name, at, Way::Left, *direction));
            page.labels.push(label(LabelKind::Local, name, end, Way::Left, Direction::Passive));
        }
        // The boxes in columns, as high as wide.
        let long = room(&mut members.iter().flat_map(|m| m.ports.iter().map(|p| &p.0)));
        let high = |m: &Member| 2 * m.ports.len().max(2) as i32;
        let step = 2 * long + 6;
        let all: i32 = members.iter().map(|m| high(m) + 6).sum();
        let limit = (f64::from(all) * f64::from(step)).sqrt() as i32;
        let start = if above.is_empty() { 10 } else { left + room(&mut above.keys()) + 6 };
        let (mut x, mut y, mut low) = (start + long, 12, 12 + 2 * above.len() as i32);
        for m in members {
            if y > 12 && y + high(m) > 12 + limit {
                (x, y) = (x + step, 12);
            }
            let at = grid(x, y);
            let field = |value: &str, down: i32| Field {
                value: value.to_owned(),
                at: at + pt(0, down),
                ..Field::default()
            };
            let mut sheet = Sheet {
                key: format!("page {}", m.name),
                page: m.page,
                name: field(&m.name, -GRID / 2),
                file: Field { hidden: true, ..field("", high(m) * GRID + 2 * GRID) },
                at,
                size: grid(long, high(m)),
                ..Sheet::default()
            };
            for (i, (name, direction)) in m.ports.iter().enumerate() {
                let at = at + grid(0, 1 + 2 * i as i32);
                let end = at + grid(-long, 0);
                page.wires.push(wire(end, at, name));
                let way = Way::Right;
                page.labels.push(label(LabelKind::Local, name, end, way, Direction::Passive));
                sheet.pins.push(SheetPin {
                    name: name.clone(),
                    at,
                    side: Way::Left,
                    direction: *direction,
                    style: TextStyle::default(),
                });
            }
            page.sheets.push(sheet);
            y += high(m) + 6;
            low = low.max(y);
        }
        let far = grid(x + long + 12, low + 24);
        page.size = pt(far.x.max(297_000_000), far.y.max(210_000_000));
        page
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups() {
        let port = |n: &str| (n.to_owned(), Direction::Input);
        let member = |page, name: &str, ports: &[&str]| Member {
            page,
            name: name.to_owned(),
            ports: ports.iter().map(|p| port(p)).collect(),
        };
        let members = [member(3, "One", &["A", "D[0..3]"]), member(4, "Two", &["A"])];
        let above = [port("A")].into_iter().collect();
        let page = Page::group("Both", &members, &above);
        assert_eq!(page.sheets.len(), 2);
        assert_eq!(page.labels.iter().filter(|l| l.name == "A").count(), 4);
        assert_eq!(page.wires.iter().filter(|w| w.bus).count(), 1);
        // Each pin has a wire to a name.
        for p in page.sheets.iter().flat_map(|s| &s.pins) {
            let w = page.wires.iter().find(|w| w.to == p.at).unwrap();
            assert!(page.labels.iter().any(|l| l.at == w.from && l.name == p.name));
        }
        let missing = Page::stand_in("Gone", 3, std::slice::from_ref(&page));
        assert_eq!(missing.labels.len(), 2);
        assert!(!is_bus("PTA1{slash}TDI") && is_bus("D[0..3]"));
    }
}
