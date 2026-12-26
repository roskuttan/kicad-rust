//! Reads the pins a second time, out of the drawing that shows the part from above. It shares
//! nothing with the reading of tables but the words on the page, so what both say is right.

use crate::page::{Page, Word};
use kurbo::Point;
use std::cmp::Ordering::Equal;

/// A drawing of a part with its pins around it.
#[derive(Clone, PartialEq, Debug)]
pub struct Pinout {
    /// Counted from 1.
    pub page: usize,
    /// Number and name. A name is empty where none was found.
    pub pins: Vec<(String, String)>,
    /// How many are at each side, from that with pin 1 on. A part with two sides has none at the
    /// second and the fourth, and one with balls has none at all.
    pub sides: [usize; 4],
    /// Where it is on the page: its first pin.
    pub at: Point,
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
        if let [(_, one)] = self.words[..] {
            return 3.0 * one.size;
        }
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

/// Numbers that touch are one word: `2019` can be pin 20 and pin 19. Where they stand in no row,
/// nothing comes of it, and `phrases` joins them again.
fn apart(page: &Page) -> Page {
    let mut out = page.clone();
    out.words.clear();
    // `Part Number` in the middle of a drawing stands for the name of the part, not for a pin.
    let is_beside = |a: &Word, b: &Word| {
        (a.base - b.base).abs() < 1.0 && (0.0..a.size).contains(&(b.from - a.to))
    };
    let is_part = |w: &Word| {
        let is_next = |v: &&Word| v.text == "Number" && is_beside(w, v);
        w.text.ends_with("Part") && page.words.iter().any(|v| is_next(&v))
    };
    let is_number = |w: &Word| {
        w.text == "Number" && page.words.iter().any(|v| v.text.ends_with("Part") && is_beside(v, w))
    };
    for w in &page.words {
        if is_number(w) {
            continue;
        }
        if is_part(w) {
            // The number of a pin can touch it: `2Part`.
            let number = w.text.trim_end_matches("Part");
            if !number.is_empty() {
                let to = w.from + (w.to - w.from) * number.len() as f64 / w.text.len() as f64;
                out.words.push(Word { text: number.to_owned(), to, ..w.clone() });
            }
            continue;
        }
        let t = w.text.as_str();
        let is_two = t.len() == 4 && t.bytes().all(|b| b.is_ascii_digit());
        let halves = is_two.then(|| (t[..2].parse::<i32>(), t[2..].parse::<i32>()));
        match halves {
            Some((Ok(a), Ok(b))) if a > 9 && b > 9 && (a - b).abs() == 1 => {
                let middle = 0.5 * (w.from + w.to);
                out.words.push(Word { text: t[..2].to_owned(), to: middle, ..w.clone() });
                out.words.push(Word { text: t[2..].to_owned(), from: middle, ..w.clone() });
            }
            _ => out.words.push(w.clone()),
        }
    }
    out
}

/// If two words stand in one line, by an edge or by their middle.
fn in_line(a: &Word, b: &Word, way: Way) -> bool {
    let is_upright = matches!(way, Way::Down | Way::Up);
    let off = if is_upright == (a.turns % 2 == 0) {
        let middle = 0.5 * (a.from + a.to - b.from - b.to);
        (a.from - b.from).abs().min((a.to - b.to).abs()).min(middle.abs())
    } else {
        (a.base - b.base).abs()
    };
    off < 0.2 * a.size
}

/// All rows of at least two numbers that count on in steps of the same length. In a strict row they
/// stand in one line, so that a number at the corner is not in the rows of both sides.
fn runs(page: &Page, is_strict: bool) -> Vec<Run<'_>> {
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
                let is_next = v.turns == w.turns
                    && (!is_strict || in_line(w, v, way))
                    && along > 0.6 * w.size
                    // Five pins leave a wide gap at the right.
                    && along < if is_strict { 9.0 } else { 14.0 } * w.size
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

/// What can be the name of a pin: everything but the numbers. Words such as `Strobe 1G` can have
/// more room between them there, and `AV` and `CC` of one name can be written apart.
fn candidates(phrases: &[Word], taken: &[&Word]) -> Vec<Word> {
    // `(1)` points to a remark below.
    let is_note = |t: &str| {
        let inside = t.strip_prefix('(').and_then(|t| t.strip_suffix(')'));
        inside.is_some_and(|t| t.bytes().all(|b| b.is_ascii_digit()))
    };
    // `[98]` is the number of the same pin of another package.
    let is_second =
        |t: &str| t.contains('[') && t.chars().all(|c| c.is_ascii_digit() || "[] ".contains(c));
    // Counters and memories have names such as `3`.
    let is_name = |p: &&Word| {
        !taken.iter().any(|t| t.middle() == p.middle())
            && p.text.chars().any(char::is_alphanumeric)
            && !is_note(&p.text)
            && !is_second(&p.text)
    };
    let mut all: Vec<Word> = phrases.iter().filter(is_name).cloned().collect();
    all.sort_by(|a, b| (a.turns, a.from).partial_cmp(&(b.turns, b.from)).unwrap_or(Equal));
    let mut i = 0;
    while i < all.len() {
        let w = &all[i];
        let next = (i + 1..all.len()).find(|&k| {
            let n = &all[k];
            let gap = (n.from - w.to) / w.size.max(n.size);
            let low = (n.base - w.base).abs() / w.size;
            n.turns == w.turns
                && (low < 0.1 && (0.0..1.0).contains(&gap) && n.size == w.size
                    || low < 0.3 && (-0.1..0.12).contains(&gap))
        });
        let Some(k) = next else {
            i += 1;
            continue;
        };
        let n = all.remove(k);
        let w = &mut all[i];
        if n.from - w.to > 0.12 * w.size {
            w.text.push(' ');
        }
        w.text += &n.text;
        w.to = n.to;
    }
    all
}

/// A name can go over several lines: `Ripple`, `carry` and `output` beside one pin. Lines that are
/// the name of another pin do not belong to it.
fn in_lines(name: &Word, chosen: &[&Word], all: &[Word], run: &Run) -> String {
    let is_upright = run.is_upright();
    if is_upright != (name.turns == 0) || name.turns == 2 {
        return name.text.clone();
    }
    let along = |w: &Word| if is_upright { w.middle().y } else { w.middle().x };
    let ends = |w: &Word| {
        let a = w.area();
        if is_upright { (a.x0, a.x1) } else { (a.y0, a.y1) }
    };
    let is_free = |w: &&Word| !chosen.iter().any(|c| std::ptr::eq(*c, *w));
    let mut lines = vec![name];
    loop {
        let next = all.iter().filter(is_free).find(|w| {
            let is_new = !lines.iter().any(|l| std::ptr::eq(*l, *w));
            // The same edge at one side, or the same middle.
            let ((a, b), (c, d)) = (ends(name), ends(w));
            let room = 0.25 * name.size;
            let is_level = (a - c).abs() < room
                || (b - d).abs() < room
                || ((a + b) - (c + d)).abs() < 2.0 * room;
            let is_near = lines.iter().any(|l| {
                let step = (along(l) - along(w)).abs() / name.size;
                (0.7..1.35).contains(&step)
            });
            // Nearer to this name than to that of any other pin.
            let far = |p: &Word| (along(p) - along(w)).abs();
            let is_mine = chosen.iter().all(|c| std::ptr::eq(*c, name) || far(c) > 1.1 * far(name));
            let is_text = w.text.chars().any(char::is_alphabetic);
            let is_same = w.turns == name.turns && (w.size - name.size).abs() < 0.1;
            is_new && is_text && is_same && is_level && is_near && is_mine
        });
        let Some(w) = next else { break };
        lines.push(w);
        if lines.len() > 3 {
            return name.text.clone();
        }
    }
    // Text that reads upwards has its first line at the left.
    lines.sort_by(|a, b| along(a).total_cmp(&along(b)));
    if name.turns == 3 {
        lines.reverse();
    }
    lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ")
}

/// The names beside these numbers, all on the same side of them.
fn names(run: &Run, all: &[Word], across: f64) -> Vec<String> {
    let mut best: (f64, Vec<String>) = (f64::INFINITY, vec![String::new(); run.words.len()]);
    let along = |w: &Word| if run.is_upright() { w.middle().y } else { w.middle().x };
    for side in [-1.0, 1.0] {
        // How far a name is from a number, if it is not too far.
        let gap = |w: &Word, p: &Word| {
            let (me, a) = (w.area(), p.area());
            let gap = match (run.is_upright(), side < 0.0) {
                (true, true) => me.x0 - a.x1,
                (true, false) => a.x0 - me.x1,
                (false, true) => me.y0 - a.y1,
                (false, false) => a.y0 - me.y1,
            };
            // Outside there is no other side that names could belong to.
            let is_outside = (side < 0.0) == matches!(run.way, Way::Down | Way::Left);
            let far = if is_outside { 2.0 * across } else { across };
            (-0.3 * w.size..(11.0 * w.size).min(far)).contains(&gap).then_some(gap)
        };
        let mut far = 0.0;
        let mut found = Vec::new();
        let mut chosen: Vec<&Word> = Vec::new();
        for (_, w) in &run.words {
            let room = 0.45 * run.step().min(1.6 * w.size);
            let near = all.iter().filter(|p| (along(p) - along(w)).abs() < room);
            let near = near.filter_map(|p| Some((gap(w, p)?, p)));
            match near.min_by(|a, b| a.0.total_cmp(&b.0)) {
                Some((gap, p)) => {
                    far += gap.max(0.0);
                    chosen.push(p);
                    found.push(p.text.clone());
                }
                None => found.push(String::new()),
            }
        }
        if chosen.len() == run.words.len() {
            found = chosen.iter().map(|p| in_lines(p, &chosen, all, run)).collect();
        }
        // Letters can be larger than the steps between the pins, so that the names spread out.
        // They still come in the order of the pins.
        if found.iter().any(String::is_empty) && found.len() > 3 {
            let mut pins: Vec<(f64, &Word)> = run.words.iter().map(|w| (along(w.1), w.1)).collect();
            let is_turned = pins[0].0 > pins[pins.len() - 1].0;
            pins.sort_by(|a, b| a.0.total_cmp(&b.0));
            let room = 1.6 * run.step();
            let range = pins[0].0 - room..pins[pins.len() - 1].0 + room;
            let mut near: Vec<&Word> = all
                .iter()
                .filter(|p| range.contains(&along(p)) && gap(pins[0].1, p).is_some())
                .collect();
            near.sort_by(|a, b| along(a).total_cmp(&along(b)));
            let fits = near.len() == pins.len()
                && near.iter().zip(&pins).all(|(p, w)| (along(p) - w.0).abs() < room);
            if fits {
                far = near.iter().zip(&pins).filter_map(|(p, w)| gap(w.1, p)).sum::<f64>().max(0.0);
                found = near.iter().map(|p| p.text.clone()).collect();
                if is_turned {
                    found.reverse();
                }
            }
        }
        let count = found.iter().filter(|f| !f.is_empty()).count();
        // Names are near. One that is missing weighs as much as a long way.
        let mean = far / count.max(1) as f64;
        let score = mean + 90.0 * (found.len() - count) as f64 / found.len() as f64;
        if count > 0 && score < best.0 {
            best = (score, found);
        }
    }
    best.1
}

/// What stands above the drawing, line by line, or else below it. The area goes from left to right
/// and from the top to the bottom.
pub(crate) fn title(
    area: (f64, f64, f64, f64),
    phrases: &[Word],
    pins: &[(String, String)],
) -> String {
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
    let is_enough = found.chars().filter(|c| c.is_alphabetic()).count() > 5;
    // `SGM2019 (TOP VIEW)` above and `SOT-23-5/SC70-5` below.
    let lacks = is_enough && crate::outline::family(&found).is_none();
    if is_enough && !lacks {
        return found;
    }
    let mut below: Vec<&Word> =
        phrases.iter().filter(mine).filter(|p| (y1 + 8.0..y1 + 60.0).contains(&p.base)).collect();
    below.sort_by(|a, b| a.base.total_cmp(&b.base));
    if lacks {
        let name = below.first().filter(|p| {
            let first = p.text.split(['-', '(', ' ']).next().unwrap_or_default();
            crate::outline::family(&p.text).is_some() && first.len() < 9
        });
        return name.map_or(found.clone(), |n| format!("{found} {}", n.text));
    }
    text(&below)
}

/// The way that numbers go on after a corner. They always count against the clock.
fn after(way: Way) -> Way {
    match way {
        Way::Down => Way::Right,
        Way::Right => Way::Up,
        Way::Up => Way::Left,
        Way::Left => Way::Down,
    }
}

/// The row that goes on around the corner behind this one.
fn around_corner<'a>(runs: &'a [Run<'a>], before: &Run) -> Option<&'a Run<'a>> {
    let way = after(before.way);
    let near = runs.iter().filter(|r| r.way == way && r.first() == before.last() + 1);
    let near = near.filter_map(|r| {
        let d = r.start() - before.end();
        // Numbers inside the outline can be a little before the corner.
        let room = 0.8 * r.step();
        let is_beyond = match way {
            Way::Right => d.x > 0.0 && d.y > -room,
            Way::Up => d.x > -room && d.y < 0.0,
            Way::Left => d.x < 0.0 && d.y < room,
            Way::Down => d.x < room && d.y > 0.0,
        };
        // Farther away, it is another drawing.
        let is_near = d.hypot() < 6.5 * before.step().max(r.step());
        (is_beyond && is_near).then_some((d.hypot(), r))
    });
    near.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, r)| r)
}

/// All drawings of parts with numbered pins at two or four sides.
pub fn read(page: &Page, number: usize) -> Vec<Pinout> {
    let page = &apart(page);
    let mut out = read_rows(page, number, true);
    // Some drawings are made by a less careful hand, also beside good ones.
    let small = read_small(page, number)
        .into_iter()
        .chain(read_corners(page, number))
        .chain(read_tab(page, number));
    for d in read_rows(page, number, false).into_iter().chain(small) {
        let is_near = |o: &Pinout| (o.at - d.at).hypot() < 12.0;
        let is_whole = d.pins.iter().all(|p| !p.1.is_empty());
        if out.is_empty() || is_whole && !out.iter().any(is_near) {
            out.push(d);
        }
    }
    out
}

/// Drawings of small parts: two pins at the left and one at the right, as in SOT-23, or three and
/// a tab, as in SOT-223 and SOT-89. A tab without a number has the name of the middle pin.
fn read_small(page: &Page, count: usize) -> Vec<Pinout> {
    let mut out = Vec::new();
    for left in runs(page, false) {
        let last = left.last();
        if left.way != Way::Down || left.first() != 1 || !(2..4).contains(&last) {
            continue;
        }
        let middle = left.start().midpoint(left.end());
        let is_beside = |w: &Word| {
            let d = w.middle() - middle;
            w.turns == 0 && (1.0..14.0 * w.size).contains(&d.x) && d.y.abs() < 0.3 * left.step()
        };
        let right = page.words.iter().find(|w| {
            let is_like = (w.size - left.words[0].1.size).abs() < 0.2 * w.size;
            number(w) == Some(last + 1) && is_like && is_beside(w)
        });
        if last == 2 && right.is_none() {
            continue;
        }
        let taken: Vec<&Word> = left.words.iter().map(|w| w.1).chain(right).collect();
        let phrases = phrases(page, &taken);
        let named = candidates(&phrases, &taken);
        let mut pins: Vec<(String, String)> = Vec::new();
        let right_run = right.map(|w| Run { way: Way::Up, words: vec![(last + 1, w)] });
        for r in std::iter::once(&left).chain(&right_run) {
            let names = names(r, &named, 100.0);
            pins.extend(r.words.iter().map(|(n, _)| n.to_string()).zip(names));
        }
        let edge = match right {
            Some(w) => w.middle().x,
            None => {
                // The name at the tab.
                let tab =
                    named.iter().filter(|p| is_beside(p) && plain(&p.text) == plain(&pins[1].1));
                let Some(x) = tab.map(|p| p.from).min_by(f64::total_cmp) else { continue };
                x
            }
        };
        // In a table the names are at the right of the numbers.
        let is_left = |(n, name): (&(u32, &Word), &(String, String))| {
            let at = n.1.middle();
            named.iter().any(|p| {
                p.text == name.1
                    && p.to < n.1.from
                    && (p.middle().y - at.y).abs() < 0.5 * left.step()
            })
        };
        let is_drawn = left.words.iter().zip(&pins).all(is_left);
        if !is_drawn || !pins.iter().all(|p| p.1.contains(char::is_alphabetic)) {
            continue;
        }
        let area = (left.start().x, edge, left.start().y, left.end().y);
        let title = title(area, &phrases, &pins);
        // Three numbers with names beside them stand in many tables and circuits.
        if !["View", "VIEW", "SOT", "SC70", "SC-70", "TO-"].iter().any(|t| title.contains(t)) {
            continue;
        }
        let sides = [last as usize, 0, usize::from(right.is_some()), 0];
        out.push(Pinout { page: count, pins, sides, at: left.start(), title });
    }
    out
}

/// Parts of 1 × 1 mm: a number in each corner, and the names above and below the body.
fn read_corners(page: &Page, count: usize) -> Vec<Pinout> {
    let words = || page.words.iter().filter(|w| w.turns == 0);
    let mut out = Vec::new();
    for first in words().filter(|w| number(w) == Some(1)) {
        // The next number against the clock is this far away.
        for way in [Way::Right, Way::Down] {
            let find = |n: u32, near: &dyn Fn(Point) -> bool| {
                let is_it = |w: &&Word| {
                    number(w) == Some(n)
                        && (w.size - first.size).abs() < 0.2 * w.size
                        && near((w.middle() - first.middle()).to_point())
                };
                words().filter(is_it).min_by(|a, b| {
                    let far = |w: &Word| (w.middle() - first.middle()).hypot();
                    far(a).total_cmp(&far(b))
                })
            };
            let side = 2.0 * first.size..14.0 * first.size;
            let level = 1.1 * first.size;
            let right = |p: Point| side.contains(&p.x) && p.y.abs() < level;
            let up = |p: Point| side.contains(&-p.y) && p.x.abs() < level;
            let down = |p: Point| side.contains(&p.y) && p.x.abs() < level;
            let found = match way {
                Way::Right => (find(2, &right), find(4, &up)),
                _ => (find(4, &right), find(2, &down)),
            };
            let (Some(two), Some(four)) = found else { continue };
            let corner = (two.middle() + (four.middle() - first.middle())) - first.middle();
            let Some(three) = find(3, &|p| (p.to_vec2() - corner).hypot() < 2.0 * level) else {
                continue;
            };
            let taken = [first, two, three, four];
            let phrases = phrases(page, &taken);
            let named = candidates(&phrases, &taken);
            let low = taken.iter().map(|w| w.middle().y).fold(f64::MIN, f64::max);
            let name = |w: &&Word| {
                let at = w.middle();
                let is_low = (at.y - low).abs() < 2.0 * level;
                let is_beyond = |p: &&Word| {
                    let d = p.middle() - at;
                    let out = if is_low { d.y } else { -d.y };
                    d.x.abs() < 1.5 * w.size
                        && (1.0..5.0 * w.size).contains(&out)
                        && p.text.contains(char::is_alphabetic)
                };
                named.iter().filter(is_beyond).min_by(|a, b| {
                    let far = |p: &Word| (p.middle().y - at.y).abs();
                    far(a).total_cmp(&far(b))
                })
            };
            let Some(names) = taken.iter().map(name).collect::<Option<Vec<&Word>>>() else {
                continue;
            };
            let pins: Vec<(String, String)> =
                (1..).map(|n: u32| n.to_string()).zip(names.iter().map(|w| w.text.clone())).collect();
            let edge = |low: bool| {
                let all = names.iter().map(|w| if low { w.base } else { w.base - w.size });
                if low { all.fold(f64::MIN, f64::max) } else { all.fold(f64::MAX, f64::min) }
            };
            let xs = || taken.iter().map(|w| w.middle().x);
            let area = (
                xs().fold(f64::MAX, f64::min),
                xs().fold(f64::MIN, f64::max),
                edge(false) + 4.0,
                edge(true) - 4.0,
            );
            let title = title(area, &phrases, &pins);
            out.push(Pinout { page: count, pins, sides: [2, 0, 2, 0], at: first.middle(), title });
        }
    }
    out
}

/// Parts with a tab at the top and the leads below, as SOT-89 and TO-252: the names stand below the
/// numbers, and the tab has the name of one of them.
fn read_tab(page: &Page, count: usize) -> Vec<Pinout> {
    let mut out = Vec::new();
    let runs = runs(page, false);
    let is_it = |r: &&Run| r.way == Way::Right && r.first() == 1 && [3, 5].contains(&r.last());
    for run in runs.iter().filter(is_it) {
        let taken: Vec<&Word> = run.words.iter().map(|w| w.1).collect();
        let phrases = phrases(page, &taken);
        let named = candidates(&phrases, &taken);
        let is_name = |p: &&Word| p.text.contains(char::is_alphabetic);
        let below = |w: &Word| {
            let at = w.middle();
            let is_below = |p: &&Word| {
                let d = p.middle() - at;
                d.x.abs() < 0.4 * run.step() && (1.0..5.0 * w.size).contains(&d.y)
            };
            let far = |p: &Word| p.middle().y - at.y;
            named.iter().filter(is_below).filter(is_name).min_by(|a, b| far(a).total_cmp(&far(b)))
        };
        let Some(names) = taken.iter().map(|w| below(w)).collect::<Option<Vec<&Word>>>() else {
            continue;
        };
        let middle = run.start().midpoint(run.end());
        let is_tab = |p: &&Word| {
            let d = p.middle() - middle;
            d.x.abs() < 0.5 * run.step()
                && (3.0 * p.size..20.0 * p.size).contains(&-d.y)
                && names.iter().any(|n| plain(&n.text) == plain(&p.text))
        };
        let Some(tab) = named.iter().find(is_tab) else { continue };
        let pins: Vec<(String, String)> = (1..)
            .map(|n: u32| n.to_string())
            .zip(names.iter().map(|w| w.text.clone()))
            .collect();
        let low = names.iter().map(|w| w.base).fold(f64::MIN, f64::max);
        let area = (run.start().x, run.end().x, tab.base - tab.size + 4.0, low - 4.0);
        let title = title(area, &phrases, &pins);
        let sides = [run.words.len(), 0, 0, 0];
        out.push(Pinout { page: count, pins, sides, at: run.start(), title });
    }
    out
}

fn read_rows(page: &Page, number: usize, is_strict: bool) -> Vec<Pinout> {
    let runs = runs(page, is_strict);
    let mut out: Vec<Pinout> = Vec::new();
    for first in runs.iter().filter(|r| r.first() == 1) {
        // The first pin can be at any corner.
        let four = || {
            let second = around_corner(&runs, first)?;
            let third = around_corner(&runs, second)?;
            let fourth = around_corner(&runs, third)?;
            let fits =
                first.words.len() == third.words.len() && second.words.len() == fourth.words.len();
            fits.then(|| vec![first, second, third, fourth])
        };
        let two = || {
            let end = first.end();
            let near = runs.iter().filter(|r| r.way == Way::Up && r.first() == first.last() + 1);
            let near = near.filter_map(|r| {
                let d = r.start() - end;
                let is_beside = d.x > 0.0 && d.y.abs() < 2.5 * first.step() && d.x < 400.0;
                is_beside.then_some((d.x, r))
            });
            let right = near.min_by(|a, b| a.0.total_cmp(&b.0))?.1;
            // Small parts have fewer pins at the right.
            let same = right.words.len() == first.words.len()
                || first.words.len() == 3 && right.words.len() == 2;
            let level = (right.end().y - first.start().y).abs() < 0.6 * first.step();
            // Of two drawings side by side, the right one has its own first pin.
            let is_other = |r: &Run| {
                let x = r.start().x;
                let is_between = x > first.start().x + 9.0 && x < right.start().x;
                r.way == Way::Down
                    && r.first() == 1
                    && is_between
                    && (r.end().y - right.start().y).abs() < 0.6 * first.step()
            };
            let is_own = !runs.iter().any(is_other);
            (first.way == Way::Down && same && level && is_own).then(|| vec![first, right])
        };
        let Some(sides) = four().or_else(two) else { continue };
        let mut pins = Vec::new();
        let taken: Vec<&Word> = sides.iter().flat_map(|r| r.words.iter().map(|w| w.1)).collect();
        let phrases = phrases(page, &taken);
        let named = candidates(&phrases, &taken);
        let side = |way: Way| sides.iter().find(|r| r.way == way);
        let (Some(left), Some(right)) = (side(Way::Down), side(Way::Up)) else { continue };
        // Not beyond the numbers at the other side.
        let far = right.start().x - left.start().x;
        let high = match (side(Way::Right), side(Way::Left)) {
            (Some(bottom), Some(top)) => bottom.start().y - top.start().y,
            _ => far,
        };
        for r in &sides {
            let across = if r.is_upright() { far } else { high } - 0.5 * left.words[0].1.size;
            let named = names(r, &named, across);
            pins.extend(r.words.iter().map(|(n, _)| n.to_string()).zip(named));
        }
        let count = |way: Way| side(way).map_or(0, |r| r.words.len());
        // In the order of the numbers.
        let counts = match sides.as_slice() {
            [a, b, c, d] => [a, b, c, d].map(|r| r.words.len()),
            _ => [count(Way::Down), 0, count(Way::Up), 0],
        };
        let top = side(Way::Left).map_or(left.start().y, |t| t.start().y.min(left.start().y));
        let bottom = side(Way::Right).map_or(left.end().y, |b| b.start().y.max(left.end().y));
        let area = (left.start().x, right.start().x, top, bottom);
        // What stands in the middle, then what is around it.
        let inside = phrases.iter().filter(|p| {
            let m = p.middle();
            sides.len() == 4
                && p.turns == 0
                && (area.0..area.1).contains(&m.x)
                && (top..bottom).contains(&m.y)
                && crate::balls::is_told(&p.text)
        });
        let mut told: Vec<String> = inside.map(|p| p.text.clone()).collect();
        told.push(title(area, &phrases, &pins));
        let title = told.join(" ");
        // At least most of them need a name.
        let named = pins.iter().filter(|p| !p.1.is_empty()).count();
        if named * 3 >= pins.len() * 2 {
            out.push(Pinout { page: number, pins, sides: counts, at: first.start(), title });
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
        let Some(pin) = list.pins.iter().find(|p| p.number == *n) else { continue };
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

/// All drawings of a page, with pins at the sides or with balls.
pub fn all(page: &Page, number: usize) -> Vec<Pinout> {
    let mut out = read(page, number);
    out.extend(crate::balls::read(page, number));
    out
}

/// The rows of numbers on a page, to see why a drawing is not found.
pub fn show(page: &Page) -> Vec<String> {
    let one = |r: &Run| {
        let (a, b) = (r.start(), r.end());
        let (from, to) = (r.first(), r.last());
        format!("{:?} {from}..{to} from {:.0} {:.0} to {:.0} {:.0}", r.way, a.x, a.y, b.x, b.y)
    };
    runs(&apart(page), true).iter().map(one).collect()
}
