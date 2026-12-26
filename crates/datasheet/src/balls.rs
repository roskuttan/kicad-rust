//! Reads the drawing of a part with balls: a grid with letters along one side and numbers along
//! the other, and a name at each place that has a ball.

use crate::page::{Page, Word};
use crate::pinout::Pinout;
use kurbo::Point;

/// The letters or the numbers along a side of the grid.
struct Axis<'a> {
    /// Where each of them is along the side: that of `A` or `1` first.
    at: Vec<f64>,
    /// Where the side is.
    side: f64,
    words: Vec<&'a Word>,
}

impl Axis<'_> {
    fn step(&self) -> f64 {
        (self.at[self.at.len() - 1] - self.at[0]).abs() / (self.at.len() - 1) as f64
    }

    fn range(&self) -> (f64, f64) {
        let (a, b) = (self.at[0], self.at[self.at.len() - 1]);
        (a.min(b), a.max(b))
    }

    /// Whether the other side of the grid begins just beside this one.
    fn is_beside(&self, other: &Axis) -> bool {
        let (low, high) = self.range();
        let away = (low - other.side).max(other.side - high);
        away > 0.3 * self.step() && away < 2.5 * self.step()
    }

    /// Which of them is nearest to a place.
    fn nearest(&self, place: f64) -> Option<usize> {
        let far = |i: &usize| (self.at[*i] - place).abs();
        let best = (0..self.at.len()).min_by(|a, b| far(a).total_cmp(&far(b)))?;
        (far(&best) < 0.62 * self.step()).then_some(best)
    }
}

/// All rows (or columns) of words that count on from `A` or from `1` in equal steps.
fn axes<'a>(page: &'a Page, is_row: bool, name: &dyn Fn(usize) -> String) -> Vec<Axis<'a>> {
    let short = page.words.iter().filter(|w| w.turns == 0 && w.text.len() <= 2);
    // Along the side, and where the side is.
    let place = |w: &Word| {
        let m = w.middle();
        if is_row { (m.x, m.y) } else { (m.y, m.x) }
    };
    let all: Vec<&Word> = short.collect();
    let mut out = Vec::new();
    for first in all.iter().filter(|w| w.text == name(0)) {
        let (start, side) = place(first);
        let level: Vec<&&Word> =
            all.iter().filter(|w| (place(w).1 - side).abs() < 0.35 * first.size).collect();
        for second in level.iter().filter(|w| w.text == name(1)) {
            let step = place(second).0 - start;
            if step.abs() < 0.8 * first.size {
                continue;
            }
            let mut at = vec![start, start + step];
            let mut words = vec![*first, **second];
            loop {
                let last = at[at.len() - 1];
                let next = level.iter().find(|w| {
                    let moved = place(w).0 - last;
                    w.text == name(at.len()) && (moved / step - 1.0).abs() < 0.25
                });
                let Some(next) = next else { break };
                at.push(place(next).0);
                words.push(next);
            }
            if at.len() >= 3 {
                out.push(Axis { at, side, words });
            }
        }
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.at.len()));
    out
}

/// Whether this tells about the part and is not the name of a pin.
pub(crate) fn is_told(text: &str) -> bool {
    let words = ["GROUP", "VIEW", "PERSPECTIVE", "TOP", "BOTTOM", "UPPER", "INDEX"];
    let is_one = |w: &str| {
        let w = w.to_uppercase();
        let w = w.trim_matches(|c: char| !c.is_alphanumeric());
        words.contains(&w)
            || w.ends_with("-PIN")
            || w == "PIN"
            || ["BGA", "LGA", "CSP", "QFP", "QFN"].iter().any(|k| w.ends_with(k))
            || crate::jeita::own_code(w).is_some()
    };
    text.split_whitespace().any(is_one)
}

/// The name at one place, that can go over several lines.
fn joined(mut words: Vec<&Word>) -> String {
    words.sort_by(|a, b| {
        let is_line = (a.base - b.base).abs() < 0.4 * a.size;
        if is_line { a.from.total_cmp(&b.from) } else { a.base.total_cmp(&b.base) }
    });
    words.iter().map(|w| w.text.as_str()).collect()
}

/// All drawings of parts with balls on a page.
pub fn read(page: &Page, number: usize) -> Vec<Pinout> {
    let letter = |i: usize| ecad_package::row_name(i as u32);
    let digit = |i: usize| (i + 1).to_string();
    let mut out: Vec<Pinout> = Vec::new();
    let mut areas: Vec<(f64, f64, f64, f64)> = Vec::new();
    // The letters are at the left, or at the top when the drawing is turned.
    for is_turned in [false, true] {
        let letters = axes(page, is_turned, &letter);
        let numbers = axes(page, !is_turned, &digit);
        for rows in &letters {
            let beside = |c: &&Axis| c.is_beside(rows) && rows.is_beside(c);
            let Some(columns) = numbers.iter().find(beside) else { continue };
            let (across, down) = if is_turned { (rows, columns) } else { (columns, rows) };
            let ((x0, x1), (y0, y1)) = (across.range(), down.range());
            let is_same = |a: &(f64, f64, f64, f64)| a.0 < x1 && x0 < a.1 && a.2 < y1 && y0 < a.3;
            if areas.iter().any(is_same) {
                continue;
            }
            let mut cells: Vec<Vec<&Word>> = vec![Vec::new(); rows.at.len() * columns.at.len()];
            let taken: Vec<&Word> = rows.words.iter().chain(&columns.words).copied().collect();
            let phrases = crate::pinout::phrases(page, &taken);
            // The empty room in the middle often tells what the part is.
            let told: Vec<&Word> =
                phrases.iter().filter(|p| p.turns == 0 && is_told(&p.text)).collect();
            let mut inside = Vec::new();
            for w in page.words.iter().filter(|w| w.turns == 0) {
                let m = w.middle();
                let (Some(x), Some(y)) = (across.nearest(m.x), down.nearest(m.y)) else { continue };
                if taken.iter().any(|a| std::ptr::eq(*a, w)) {
                    continue;
                }
                let part_of = |p: &&&Word| {
                    (p.base - w.base).abs() < 0.3 * w.size && (p.from..p.to).contains(&m.x)
                };
                if let Some(p) = told.iter().find(part_of) {
                    if !inside.contains(&p.text) {
                        inside.push(p.text.clone());
                    }
                    continue;
                }
                let (row, column) = if is_turned { (x, y) } else { (y, x) };
                cells[row * columns.at.len() + column].push(w);
            }
            let mut pins = Vec::new();
            for (i, words) in cells.into_iter().enumerate().filter(|c| !c.1.is_empty()) {
                let (row, column) = (i / columns.at.len(), i % columns.at.len());
                pins.push((format!("{}{}", letter(row), column + 1), joined(words)));
            }
            if pins.len() * 5 < rows.at.len() * columns.at.len() {
                continue;
            }
            areas.push((x0, x1, y0, y1));
            let area = (x0, x1, y0 - across.step().min(30.0), y1 + down.step());
            inside.push(crate::pinout::title(area, &phrases, &pins));
            let title = inside.join(" ");
            out.push(Pinout { page: number, pins, sides: [0; 4], at: Point::new(x0, y0), title });
        }
    }
    out
}
