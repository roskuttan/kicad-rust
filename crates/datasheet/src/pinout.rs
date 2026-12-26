//! Reads the pins a second time, out of the drawing that shows the part from above. It shares
//! nothing with the reading of tables but the words on the page, so what both say is right.

use crate::page::{Page, Word};
use kurbo::Point;

/// A drawing of a part with its pins around it.
#[derive(Clone, PartialEq, Debug)]
pub struct Pinout {
    /// Counted from 1.
    pub page: usize,
    /// Number and name. A name is empty where none was found.
    pub pins: Vec<(u32, String)>,
    /// How many are at the left, the bottom, the right and the top. A part with two sides has none
    /// at the bottom and the top.
    pub sides: [usize; 4],
    /// What is written near it: often the name of the package.
    pub title: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Way {
    Down,
    Right,
    Up,
    Left,
}

/// Numbers in a row that count on.
#[derive(Clone, Debug)]
struct Run<'a> {
    way: Way,
    words: Vec<(u32, &'a Word)>,
}

impl Run<'_> {
    fn first(&self) -> u32 {
        self.words[0].0
    }

    fn last(&self) -> u32 {
        self.words[self.words.len() - 1].0
    }

    fn start(&self) -> Point {
        self.words[0].1.middle()
    }

    fn end(&self) -> Point {
        self.words[self.words.len() - 1].1.middle()
    }

    fn step(&self) -> f64 {
        (self.end() - self.start()).hypot() / (self.words.len().max(2) - 1) as f64
    }

    fn is_upright(&self) -> bool {
        matches!(self.way, Way::Down | Way::Up)
    }
}

fn number(w: &Word) -> Option<u32> {
    let t = w.text.trim_matches(|c| "[]()".contains(c));
    let is_number = (1..=3).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_digit());
    let n = t.parse().ok()?;
    (is_number && n > 0 && !t.starts_with('0')).then_some(n)
}

/// All rows of at least two numbers that count on in steps of the same length.
fn runs(page: &Page) -> Vec<Run<'_>> {
    let all: Vec<(u32, &Word)> = page.words.iter().filter_map(|w| Some((number(w)?, w))).collect();
    let mut out: Vec<Run> = Vec::new();
    for way in [Way::Down, Way::Right, Way::Up, Way::Left] {
        // How far the next number is along the way, and beside it.
        let from_to = |a: &Word, b: &Word| {
            let d = b.middle() - a.middle();
            match way {
                Way::Down => (d.y, d.x),
                Way::Right => (d.x, d.y),
                Way::Up => (-d.y, d.x),
                Way::Left => (-d.x, d.y),
            }
        };
        let next = |n: u32, w: &Word, step: Option<f64>| {
            let near = all.iter().filter(|(m, _)| *m == n + 1).filter_map(|(m, v)| {
                let (along, beside) = from_to(w, v);
                let is_next = along > 0.6 * w.size
                    && along < 9.0 * w.size
                    && beside.abs() < 0.75 * w.size
                    && (v.size - w.size).abs() < 0.2 * w.size
                    && step.is_none_or(|s| (along - s).abs() < 0.3 * s);
                is_next.then_some((along, (*m, *v)))
            });
            near.min_by(|a, b| a.0.total_cmp(&b.0))
        };
        for &(n, w) in &all {
            // Only from where a row begins.
            let is_middle = out
                .iter()
                .any(|r| r.way == way && r.words.iter().skip(1).any(|(_, v)| std::ptr::eq(*v, w)));
            if is_middle {
                continue;
            }
            let mut words = vec![(n, w)];
            let mut step = None;
            while let Some((along, found)) =
                next(words[words.len() - 1].0, words[words.len() - 1].1, step)
            {
                step = Some(step.unwrap_or(along));
                words.push(found);
            }
            if words.len() > 1 {
                // A row that began later is part of this one.
                let known = |r: &Run| {
                    r.way == way && words.iter().any(|(_, v)| std::ptr::eq(*v, r.words[0].1))
                };
                out.retain(|r| !known(r));
                out.push(Run { way, words });
            }
        }
    }
    out
}

/// Words with only a space between them.
pub(crate) fn phrases(page: &Page, taken: &[&Word]) -> Vec<Word> {
    let is_taken = |w: &Word| taken.iter().any(|t| t.middle() == w.middle());
    let mut words: Vec<&Word> = page.words.iter().collect();
    words.sort_by(|a, b| {
        (a.turns, (a.base * 2.0).round() as i64)
            .cmp(&(b.turns, (b.base * 2.0).round() as i64))
            .then(a.from.total_cmp(&b.from))
    });
    let mut out: Vec<Word> = Vec::new();
    for w in words {
        let mut w = w.clone();
        if w.has_bar {
            w.text = format!("~{{{}}}", w.text);
        }
        match out.last_mut() {
            Some(l)
                if l.turns == w.turns
                    && (l.base - w.base).abs() < 0.3 * w.size
                    && (-0.2..0.45).contains(&((w.from - l.to) / w.size.max(1.0)))
                    && !is_taken(l)
                    && !is_taken(&w) =>
            {
                if w.from - l.to > 0.08 * w.size {
                    l.text.push(' ');
                }
                l.text += &w.text;
                l.to = w.to;
            }
            _ => out.push(w),
        }
    }
    out
}

/// The names beside these numbers, all on the same side of them.
fn names(run: &Run, phrases: &[Word], across: f64, taken: &[&Word]) -> Vec<String> {
    let mut best: (f64, Vec<String>) = (f64::INFINITY, vec![String::new(); run.words.len()]);
    for side in [-1.0, 1.0] {
        let mut far = 0.0;
        let mut found = Vec::new();
        for (_, w) in &run.words {
            let me = w.area();
            let near = phrases.iter().filter_map(|p| {
                // Counters and memories have names such as `3`.
                let is_number = taken.iter().any(|t| t.middle() == p.middle());
                if is_number || !p.text.chars().any(char::is_alphanumeric) {
                    return None;
                }
                let (a, m) = (p.area(), p.middle());
                let (beside, gap) = if run.is_upright() {
                    let gap = if side < 0.0 { me.x0 - a.x1 } else { a.x0 - me.x1 };
                    (m.y - w.middle().y, gap)
                } else {
                    let gap = if side < 0.0 { me.y0 - a.y1 } else { a.y0 - me.y1 };
                    (m.x - w.middle().x, gap)
                };
                let is_near = beside.abs() < 0.45 * run.step().min(1.6 * w.size)
                    && (-0.3 * w.size..(11.0 * w.size).min(across)).contains(&gap);
                is_near.then_some((gap, p.text.clone()))
            });
            match near.min_by(|a, b| a.0.total_cmp(&b.0)) {
                Some((gap, text)) => {
                    far += gap.max(0.0);
                    found.push(text);
                }
                None => found.push(String::new()),
            }
        }
        let count = found.iter().filter(|f| !f.is_empty()).count();
        // Names are near. One that is missing weighs as much as a long way.
        let mean = far / count.max(1) as f64;
        let score = mean + 40.0 * (found.len() - count) as f64 / found.len() as f64;
        if count > 0 && score < best.0 {
            best = (score, found);
        }
    }
    best.1
}

/// What stands above the drawing, line by line, or else below it. The area goes from left to right
/// and from the top to the bottom.
fn title(area: (f64, f64, f64, f64), phrases: &[Word], pins: &[(u32, String)]) -> String {
    let (x0, x1, y0, y1) = area;
    let mine = |p: &&Word| {
        let x = p.middle().x;
        p.turns == 0
            && (x0 - 60.0..x1 + 60.0).contains(&x)
            && !pins.iter().any(|(_, n)| *n == p.text)
    };
    let mut above: Vec<&Word> = phrases.iter().filter(mine).filter(|p| p.base < y0 - 4.0).collect();
    above.sort_by(|a, b| b.base.total_cmp(&a.base));
    let mut lines: Vec<&Word> = Vec::new();
    let mut last = y0;
    for p in above {
        let room = if lines.is_empty() { 60.0 } else { 1.9 * p.size };
        if last - p.base > room {
            break;
        }
        // Several in one line count as one step.
        last = p.base;
        lines.push(p);
    }
    lines.reverse();
    let text = |l: &[&Word]| l.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join(" ");
    let found = text(&lines);
    if found.chars().filter(|c| c.is_alphabetic()).count() > 5 {
        return found;
    }
    let mut below: Vec<&Word> =
        phrases.iter().filter(mine).filter(|p| (y1 + 8.0..y1 + 60.0).contains(&p.base)).collect();
    below.sort_by(|a, b| a.base.total_cmp(&b.base));
    text(&below)
}

/// All drawings of parts with numbered pins at two or four sides.
pub fn read(page: &Page, number: usize) -> Vec<Pinout> {
    let runs = runs(page);
    let mut out: Vec<Pinout> = Vec::new();
    for left in runs.iter().filter(|r| r.way == Way::Down && r.first() == 1) {
        let follows = |before: &Run, way: Way| {
            let end = before.end();
            let near = runs.iter().filter(|r| r.way == way && r.first() == before.last() + 1);
            let near = near.filter_map(|r| {
                let d = r.start() - end;
                let is_beyond = match way {
                    Way::Right => d.x > 0.0 && d.y > 0.0,
                    Way::Up if before.way == Way::Down => {
                        d.x > 0.0 && d.y.abs() < 2.5 * left.step()
                    }
                    Way::Up => d.x > 0.0 && d.y < 0.0,
                    _ => d.x < 0.0 && d.y < 0.0,
                };
                (is_beyond
                    && d.hypot()
                        < if way == Way::Up && before.way == Way::Down {
                            400.0
                        } else {
                            6.5 * before.step().max(r.step())
                        })
                .then_some((d.hypot(), r))
            });
            near.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, r)| r)
        };
        let four = follows(left, Way::Right).and_then(|bottom| {
            let right = follows(bottom, Way::Up)?;
            let top = follows(right, Way::Left)?;
            let fits =
                left.words.len() == right.words.len() && bottom.words.len() == top.words.len();
            fits.then(|| vec![left, bottom, right, top])
        });
        let two = || {
            let right = follows(left, Way::Up)?;
            // Small parts have fewer pins at the right.
            let same = right.words.len() == left.words.len()
                || left.words.len() == 3 && right.words.len() == 2;
            let level = (right.end().y - left.start().y).abs() < 0.6 * left.step();
            (same && level).then(|| vec![left, right])
        };
        let Some(sides) = four.or_else(two) else { continue };
        let mut pins = Vec::new();
        let taken: Vec<&Word> = sides.iter().flat_map(|r| r.words.iter().map(|w| w.1)).collect();
        let phrases = phrases(page, &taken);
        // Not beyond the numbers at the other side.
        let far = sides[sides.len() / 2].start().x - left.start().x;
        let high = if sides.len() == 4 { sides[1].start().y - sides[3].start().y } else { far };
        for r in &sides {
            let across = if r.is_upright() { far } else { high } - 0.5 * left.words[0].1.size;
            let named = names(r, &phrases, across, &taken);
            pins.extend(r.words.iter().map(|(n, _)| *n).zip(named));
        }
        let count = |i: usize| sides.get(i).map_or(0, |r| r.words.len());
        let counts = if sides.len() == 4 {
            [count(0), count(1), count(2), count(3)]
        } else {
            [count(0), 0, count(1), 0]
        };
        let around =
            (left.start().x, sides[sides.len() / 2].start().x, left.start().y, left.end().y);
        let top = if sides.len() == 4 { sides[3].start().y.min(around.2) } else { around.2 };
        let title =
            title((around.0, around.1, top, around.3.max(sides[1].start().y)), &phrases, &pins);
        // At least most of them need a name.
        let named = pins.iter().filter(|p| !p.1.is_empty()).count();
        if named * 3 >= pins.len() * 2 {
            out.push(Pinout { page: number, pins, sides: counts, title });
        }
    }
    out
}

/// The letters and digits of a name, so that it can be compared. `IN+` is `INP` and `IN-` is `INN`.
pub fn plain(name: &str) -> String {
    let all: Vec<char> = name.chars().collect();
    let sign = |i: usize| {
        // `CS-B` only joins two words.
        let joins = i > 0
            && all[i - 1].is_alphanumeric()
            && all.get(i + 1).is_some_and(|c| c.is_alphanumeric());
        match all[i] {
            '+' => Some('P'),
            '-' | '\u{2212}' | '\u{2013}' if !joins => Some('N'),
            c if c.is_alphanumeric() => Some(c),
            _ => None,
        }
    };
    (0..all.len()).filter_map(sign).flat_map(char::to_uppercase).collect()
}

/// How many pins have the same name in both, and how many have both a name.
pub fn agree(list: &crate::pins::PinList, drawn: &Pinout) -> (usize, usize) {
    let (mut same, mut both) = (0, 0);
    for (n, name) in drawn.pins.iter().filter(|p| !p.1.is_empty()) {
        let Some(pin) = list.pins.iter().find(|p| p.number == n.to_string()) else { continue };
        both += 1;
        let drawn = plain(name);
        let all = std::iter::once(&pin.name).chain(&pin.others).map(|n| plain(n));
        // Drawings and tables both leave out some of many uses.
        let is_same = |t: String| {
            t == drawn
                || t.len() > 2 && drawn.starts_with(&t)
                || drawn.len() > 2 && t.starts_with(&drawn)
        };
        if all.into_iter().any(is_same) {
            same += 1;
        }
    }
    (same, both)
}
