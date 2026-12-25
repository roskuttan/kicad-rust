//! Boxes that stand for several equal circuits, such as `Repeat(CH,1,8)`. They become a page of
//! their own with one box for each circuit, so the sheet they are on looks as it did.

use super::page::GRID;
use ecad_geom::{Nm, Pt, pt};
use ecad_import::schematic::{
    Direction, Label, LabelKind, Page, Pen, Sheet, SheetPin, TextStyle, Way, Wire,
};

/// `Repeat(NAME,first,last)`.
#[derive(Clone, Debug, PartialEq)]
pub struct Repeat {
    pub name: String,
    pub first: u32,
    pub last: u32,
}

/// What is between the braces of `Repeat(...)`.
fn inside(text: &str) -> Option<&str> {
    let text = text.trim();
    let head = text.get(.."repeat".len())?;
    let rest = text["repeat".len()..].trim_start();
    let rest = rest.strip_prefix('(')?.strip_suffix(')')?;
    head.eq_ignore_ascii_case("repeat").then_some(rest.trim())
}

impl Repeat {
    pub fn of(designator: &str) -> Option<Repeat> {
        let mut parts = inside(designator)?.split(',').map(str::trim);
        let name = parts.next()?.to_owned();
        let (a, b) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
        let (first, last) = if a <= b { (a, b) } else { (b, a) };
        // More would be a mistake.
        (parts.next().is_none() && last - first < 1000).then_some(Repeat { name, first, last })
    }

    fn all(&self, name: &str) -> String {
        format!("{name}[{}..{}]", self.first, self.last)
    }

    /// Takes a box apart. It leads to the page that is returned, whose number is `index`.
    pub fn spread(&self, sheet: &mut Sheet, index: usize, name: String) -> Page {
        let below = std::mem::replace(&mut sheet.page, index);
        sheet.name.value = format!("{}{}-{}", self.name, self.first, self.last);
        let grid = |n: i32| n * GRID;
        // The names of all pins with a wire each, on the left.
        let mut page = Page { name, ..Page::default() };
        let mut row = 10;
        let mut seen: Vec<&str> = Vec::new();
        for p in &sheet.pins {
            if seen.contains(&p.name.as_str()) {
                continue;
            }
            seen.push(&p.name);
            let label = |kind, name: String, at: Pt, way| Label {
                kind,
                name,
                at,
                way,
                direction: p.direction,
                style: p.style.clone(),
            };
            let at = pt(grid(20), grid(row));
            let Some(member) = inside(&p.name) else {
                page.wires.push(line(at, at + pt(grid(8), 0), false));
                page.labels.push(label(LabelKind::Hierarchical, p.name.clone(), at, Way::Left));
                let end = at + pt(grid(8), 0);
                page.labels.push(label(LabelKind::Local, p.name.clone(), end, Way::Left));
                row += 2;
                continue;
            };
            let count = (self.last - self.first + 1) as i32;
            let corner = at + pt(grid(2), 0);
            page.labels.push(label(LabelKind::Hierarchical, self.all(member), at, Way::Left));
            page.wires.push(line(at, corner, true));
            page.wires.push(line(corner, corner + pt(0, grid(count)), true));
            for i in 0..count {
                let from = corner + pt(0, grid(i));
                let to = from + pt(GRID, GRID);
                page.entries.push(line(from, to, false));
                let end = to + pt(grid(5), 0);
                page.wires.push(line(to, end, false));
                let name = format!("{member}{}", self.first + i as u32);
                page.labels.push(label(LabelKind::Local, name, end, Way::Left));
            }
            row += count + 2;
        }

        // The boxes in columns, as high as wide.
        let longest = sheet.pins.iter().map(|p| p.name.len() as i32).max().unwrap_or(0);
        let stub = grid(longest.clamp(4, 40) / 2 + 3);
        let above = if sheet.pins.iter().any(|p| p.side.is_vertical()) { 2 * stub } else { 0 };
        let step = pt(sheet.size.x + 2 * stub + grid(4), sheet.size.y + above + grid(6));
        let step = pt(up(step.x), up(step.y));
        let count = (self.last - self.first + 1) as i32;
        let rows = (1..count).find(|n| n * step.y >= (count + n - 1) / n * step.x).unwrap_or(count);
        let start = pt(grid(36) + stub, grid(10) + up(above / 2));
        let mut far = pt(0, grid(row));
        for i in 0..count {
            let at = start + pt(i / rows * step.x, i % rows * step.y);
            let number = self.first + i as u32;
            let moved = |p: Pt| p - sheet.at + at;
            let mut one = Sheet {
                key: format!("{} {number}", sheet.key),
                page: below,
                at,
                pins: Vec::new(),
                ..sheet.clone()
            };
            one.name.value = format!("{}{number}", self.name);
            (one.name.at, one.file.at) = (moved(one.name.at), moved(one.file.at));
            for p in &sheet.pins {
                let (own, outside) = match inside(&p.name) {
                    Some(name) => (name.to_owned(), format!("{name}{number}")),
                    None => (p.name.clone(), p.name.clone()),
                };
                let at = moved(p.at);
                let end = at + p.side.point(stub);
                page.wires.push(line(at, end, ecad_project::bus::is_bus(&p.name)));
                page.labels.push(Label {
                    kind: LabelKind::Local,
                    name: outside,
                    at: end,
                    way: p.side.back(),
                    direction: Direction::Passive,
                    style: TextStyle { color: None, ..p.style.clone() },
                });
                one.pins.push(SheetPin { name: own, at, ..p.clone() });
            }
            far = pt(far.x.max(at.x + sheet.size.x + stub), far.y.max(at.y + step.y));
            page.sheets.push(one);
        }
        page.size = pt((far.x + grid(10)).max(grid(117)), (far.y + grid(30)).max(grid(83)));
        for p in &mut sheet.pins {
            if let Some(member) = inside(&p.name) {
                p.name = self.all(member);
            }
        }
        page
    }
}

fn line(from: Pt, to: Pt, bus: bool) -> Wire {
    Wire { from, to, bus, pen: Pen::default() }
}

fn up(n: Nm) -> Nm {
    (n + GRID - 1) / GRID * GRID
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let r = Repeat::of("REPEAT(PD, 1,8)").unwrap();
        assert_eq!(r, Repeat { name: "PD".to_owned(), first: 1, last: 8 });
        assert_eq!(Repeat::of("Repeat(PD)"), None);
        assert_eq!(Repeat::of("Repeater"), None);
        assert_eq!(inside("Repeat(OUT)"), Some("OUT"));
    }
}
