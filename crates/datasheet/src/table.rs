//! Tables on a page: by the lines around their cells, or by the empty room between columns.

use crate::page::{Page, Rule, Word};
use kurbo::Rect;

/// A line of text in a cell.
#[derive(Clone, PartialEq, Debug)]
pub struct Line {
    pub text: String,
    pub base: f64,
}

/// What stands in one cell.
pub type Cell = Vec<Line>;

/// A cell over several rows or columns is in each of them.
#[derive(Clone, PartialEq, Debug)]
pub struct Table {
    /// Counted from 1.
    pub page: usize,
    pub area: Rect,
    pub rows: Vec<Vec<Cell>>,
    /// Where the columns are, from the left edge of the first to the right edge of the last.
    pub columns: Vec<f64>,
}

pub fn text_of(cell: &[Line]) -> String {
    cell.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ")
}

/// Words that stand in lines.
fn lines_of(words: &mut [&Word]) -> Cell {
    words.sort_by(|a, b| a.turns.cmp(&b.turns).then(a.base.total_cmp(&b.base)));
    let mut lines: Vec<(f64, f64, u8, Vec<&Word>)> = Vec::new();
    for w in words.iter() {
        match lines.last_mut() {
            Some((base, size, turns, all))
                if *turns == w.turns && (w.base - *base).abs() < 0.45 * size.max(w.size) =>
            {
                all.push(w);
            }
            _ => lines.push((w.base, w.size, w.turns, vec![w])),
        }
    }
    let line = |(base, _, _, mut all): (f64, f64, u8, Vec<&Word>)| {
        all.sort_by(|a, b| a.from.total_cmp(&b.from));
        let mut text = String::new();
        let mut end = f64::NEG_INFINITY;
        let size = all.iter().map(|w| w.size).fold(0.0, f64::max);
        for w in &all {
            // A small raised number points to a note.
            let is_note = w.size < 0.8 * size
                && w.base < base - 0.1 * size
                && w.text.chars().all(|c| c.is_ascii_digit() || "(),*".contains(c));
            if is_note {
                continue;
            }
            if !text.is_empty() && w.from - end > 0.08 * w.size {
                text.push(' ');
            }
            if w.has_bar && !w.text.contains("~{") {
                text += &format!("~{{{}}}", w.text);
            } else {
                text += &w.text;
            }
            end = w.to;
        }
        Line { text, base }
    };
    lines.into_iter().map(line).filter(|l| !l.text.is_empty()).collect()
}

/// Two places nearer than this are the same edge.
const NEAR: f64 = 2.0;

fn cluster(mut all: Vec<f64>) -> Vec<f64> {
    all.sort_by(f64::total_cmp);
    let mut out: Vec<f64> = Vec::new();
    for v in all {
        if out.last().is_none_or(|l| v - l > NEAR) {
            out.push(v);
        }
    }
    out
}

/// All tables with lines between their rows.
pub fn ruled(page: &Page, number: usize) -> Vec<Table> {
    // Lines that touch belong to one table.
    let (n, all) = (page.across.len(), page.across.len() + page.down.len());
    let mut group: Vec<usize> = (0..all).collect();
    fn root(group: &mut [usize], mut i: usize) -> usize {
        while group[i] != i {
            group[i] = group[group[i]];
            i = group[i];
        }
        i
    }
    for (i, a) in page.across.iter().enumerate() {
        for (j, d) in page.down.iter().enumerate() {
            let meets = (a.from - NEAR..a.to + NEAR).contains(&d.at)
                && (d.from - NEAR..d.to + NEAR).contains(&a.at);
            if meets {
                let (x, y) = (root(&mut group, i), root(&mut group, n + j));
                group[x] = y;
            }
        }
    }
    let mut out = Vec::new();
    for r in 0..all {
        if root(&mut group, r) != r {
            continue;
        }
        let across: Vec<Rule> =
            (0..n).filter(|&i| root(&mut group, i) == r).map(|i| page.across[i]).collect();
        let down: Vec<Rule> =
            (n..all).filter(|&i| root(&mut group, i) == r).map(|i| page.down[i - n]).collect();
        if across.len() >= 2 && !down.is_empty() {
            out.extend(grid(page, number, &across, &down));
        }
    }
    out
}

fn grid(page: &Page, number: usize, across: &[Rule], down: &[Rule]) -> Option<Table> {
    let ends = |all: &[Rule]| {
        let low = all.iter().map(|r| r.from).fold(f64::INFINITY, f64::min);
        let high = all.iter().map(|r| r.to).fold(f64::NEG_INFINITY, f64::max);
        [low, high]
    };
    // Tables that are open at their sides have no line there.
    let xs = cluster(down.iter().map(|d| d.at).chain(ends(across)).collect());
    let ys = cluster(across.iter().map(|a| a.at).chain(ends(down)).collect());
    if xs.len() < 3 || ys.len() < 3 || xs.len() > 60 || ys.len() > 400 {
        return None;
    }
    let (w, h) = (xs.len() - 1, ys.len() - 1);
    let mut group: Vec<usize> = (0..w * h).collect();
    let has = |all: &[Rule], at: f64, along: f64| {
        all.iter().any(|r| (r.at - at).abs() <= NEAR && (r.from..r.to).contains(&along))
    };
    // Cells without a line between them are one. The first of them stands for all.
    for y in 0..h {
        for x in 0..w {
            let (mx, my) = ((xs[x] + xs[x + 1]) / 2.0, (ys[y] + ys[y + 1]) / 2.0);
            let me = y * w + x;
            let mut join = |other: usize| {
                let (a, b) = (group[me], group[other]);
                let (low, high) = (a.min(b), a.max(b));
                group.iter_mut().filter(|g| **g == high).for_each(|g| *g = low);
            };
            if x > 0 && !has(down, xs[x], my) {
                join(me - 1);
            }
            if y > 0 && !has(across, ys[y], mx) {
                join(me - w);
            }
        }
    }
    let area = Rect::new(xs[0], ys[0], xs[w], ys[h]);
    let mut words: Vec<Vec<&Word>> = vec![Vec::new(); w * h];
    for word in &page.words {
        let m = word.middle();
        let find = |edges: &[f64], v: f64| edges.windows(2).position(|e| (e[0]..e[1]).contains(&v));
        if let (Some(x), Some(y)) = (find(&xs, m.x), find(&ys, m.y)) {
            words[group[y * w + x]].push(word);
        }
    }
    let cells: Vec<Cell> = words.iter_mut().map(|w| lines_of(w)).collect();
    let rows: Vec<Vec<Cell>> =
        (0..h).map(|y| (0..w).map(|x| cells[group[y * w + x]].clone()).collect()).collect();
    if rows.iter().flatten().filter(|c| !c.is_empty()).count() < 4 {
        return None;
    }
    Some(Table { page: number, area, rows, columns: xs })
}

/// Lines of text over the whole page, from top to bottom.
fn text_lines(page: &Page) -> Vec<Vec<&Word>> {
    let mut words: Vec<&Word> = page.words.iter().filter(|w| w.turns == 0).collect();
    words.sort_by(|a, b| a.base.total_cmp(&b.base));
    let mut lines: Vec<Vec<&Word>> = Vec::new();
    for w in words {
        match lines.last_mut() {
            Some(l) if w.base - l[0].base < 0.35 * w.size.max(l[0].size) => l.push(w),
            _ => lines.push(vec![w]),
        }
    }
    for l in &mut lines {
        l.sort_by(|a, b| a.from.total_cmp(&b.from));
    }
    lines
}

/// Whether these words are the heading of a table of pins.
fn is_heading(line: &[&Word]) -> bool {
    let words: Vec<String> = line
        .iter()
        .flat_map(|w| w.text.split(|c: char| !c.is_alphanumeric() && c != '/' && c != '#'))
        .map(str::to_uppercase)
        .collect();
    let has = |all: &[&str]| words.iter().any(|w| all.contains(&w.as_str()));
    let is_pin = has(&["PIN", "PINS", "BALL", "TERMINAL", "LEAD", "PAD", "NO", "NUMBER", "#"]);
    let is_name = has(&["NAME", "SYMBOL", "SIGNAL", "MNEMONIC", "PIN"]);
    let is_more = has(&["DESCRIPTION", "FUNCTION", "FUNCTIONS", "TYPE", "I/O", "DESCRIPTIONS"]);
    // `Pin Descriptions` above the table is its title: the words of a heading stand apart.
    let is_spread = line.windows(2).any(|w| w[1].from - w[0].to > 0.9 * w[0].size);
    line.len() <= 24 && is_pin && is_name && is_more && is_spread
}

/// Tables of pins whose columns are only told apart by the room between them.
pub fn loose(page: &Page, number: usize) -> Vec<Table> {
    let lines = text_lines(page);
    let mut out: Vec<Table> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if !is_heading(&lines[i]) {
            i += 1;
            continue;
        }
        let start = i;
        let size = lines[i][0].size.max(5.0);
        // Room that stays free from here on down.
        let covers = |line: &[&Word]| -> Vec<(f64, f64)> {
            line.iter().map(|w| (w.from - 0.12 * size, w.to + 0.12 * size)).collect()
        };
        let mut gaps: Vec<(f64, f64)> = vec![(0.0, page.size.0)];
        let without = |gaps: &[(f64, f64)], covered: &[(f64, f64)]| {
            let mut now = gaps.to_vec();
            for &(a, b) in covered {
                now = now
                    .into_iter()
                    .flat_map(|(x, y)| [(x, y.min(a)), (x.max(b), y)])
                    .filter(|(x, y)| y - x > 0.45 * size)
                    .collect();
                now.sort_by(|p, q| p.0.total_cmp(&q.0));
                now.dedup();
            }
            now
        };
        let mut end = i + 1;
        while end < lines.len() {
            let line = &lines[end];
            if line[0].base - lines[end - 1][0].base > 4.5 * size {
                break;
            }
            let next = without(&gaps, &covers(line));
            // Both margins and at least one gap have to stay.
            if next.len() < 3 {
                break;
            }
            gaps = next;
            end += 1;
        }
        i = end.max(start + 1);
        if end - start < 3 || gaps.len() < 3 {
            continue;
        }
        let xs: Vec<f64> = {
            let inner = gaps[1..gaps.len() - 1].iter().map(|(a, b)| (a + b) / 2.0);
            std::iter::once(gaps[0].1 - 1.0)
                .chain(inner)
                .chain([gaps[gaps.len() - 1].0 + 1.0])
                .collect()
        };
        let (top, bottom) = (lines[start][0].base - size, lines[end - 1][0].base + 0.4 * size);
        // Lines across the whole table part its rows, if there are enough of them.
        let wide = 0.6 * (xs[xs.len() - 1] - xs[0]);
        let rules: Vec<f64> = page
            .across
            .iter()
            .filter(|r| r.to - r.from > wide && (top..bottom).contains(&r.at))
            .map(|r| r.at)
            .collect();
        let body = &lines[start..end];
        let column = |w: &Word| {
            let m = (w.from + w.to) / 2.0;
            xs.windows(2).position(|e| (e[0]..e[1]).contains(&m))
        };
        let starts_row = |k: usize| -> bool {
            if k == 0 {
                return true;
            }
            if rules.len() > 3 {
                let (a, b) = (body[k - 1][0].base, body[k][0].base);
                return rules.iter().any(|r| (a..b).contains(r));
            }
            // Something in both of the first columns begins a new pin.
            let filled = |c| body[k].iter().any(|w| column(w) == Some(c));
            filled(0) && (xs.len() < 4 || filled(1))
        };
        let mut rows: Vec<Vec<Vec<&Word>>> = Vec::new();
        for (k, line) in body.iter().enumerate() {
            if starts_row(k) {
                rows.push(vec![Vec::new(); xs.len() - 1]);
            }
            let Some(row) = rows.last_mut() else { continue };
            for w in line {
                if let Some(c) = column(w) {
                    row[c].push(w);
                }
            }
        }
        let rows = rows
            .into_iter()
            .map(|r| r.into_iter().map(|mut c| lines_of(&mut c)).collect())
            .collect();
        let area = Rect::new(xs[0], top, xs[xs.len() - 1], bottom);
        out.push(Table { page: number, area, rows, columns: xs });
    }
    out
}

/// Tables with lines only between their rows: the columns are the room that stays free.
pub fn barred(page: &Page, number: usize) -> Vec<Table> {
    let mut out: Vec<Table> = Vec::new();
    let mut left: Vec<Rule> = page.across.clone();
    left.sort_by(|a, b| a.at.total_cmp(&b.at));
    while let Some(first) = left.first().copied() {
        let is_like = |r: &Rule| (r.from - first.from).abs() < 3.0 && (r.to - first.to).abs() < 3.0;
        let (same, rest): (Vec<Rule>, Vec<Rule>) = left.into_iter().partition(is_like);
        left = rest;
        let ys = cluster(same.iter().map(|r| r.at).collect());
        let is_wide = first.to - first.from > 0.4 * page.size.0;
        // With lines down, it is a table with cells.
        let is_parted = page.down.iter().any(|d| {
            (first.from + 9.0..first.to - 9.0).contains(&d.at)
                && d.from < ys[ys.len() - 1]
                && d.to > ys[0]
        });
        if ys.len() < 5 || !is_wide || is_parted {
            continue;
        }
        let area = Rect::new(first.from, ys[0], first.to, ys[ys.len() - 1]);
        let words: Vec<(usize, &Word)> = page
            .words
            .iter()
            .filter(|w| w.turns == 0 && area.contains(w.middle()))
            .filter_map(|w| {
                let y = w.middle().y;
                Some((ys.windows(2).position(|e| (e[0]..e[1]).contains(&y))?, w))
            })
            .collect();
        // The heading may reach over several columns, so only the rows below it count.
        let mut covered: Vec<(f64, f64)> =
            words.iter().filter(|(r, _)| *r > 0).map(|(_, w)| (w.from, w.to)).collect();
        covered.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut blocks: Vec<(f64, f64)> = Vec::new();
        for (a, b) in covered {
            match blocks.last_mut() {
                Some((_, to)) if a < *to + 4.0 => *to = to.max(b),
                _ => blocks.push((a, b)),
            }
        }
        if blocks.len() < 2 {
            continue;
        }
        // Text begins at the left of its column.
        let inner = blocks[1..].iter().map(|b| b.0 - 2.0);
        let xs: Vec<f64> = [area.x0].into_iter().chain(inner).chain([area.x1]).collect();
        let mut rows: Vec<Vec<Vec<&Word>>> = vec![vec![Vec::new(); xs.len() - 1]; ys.len() - 1];
        for (r, w) in words {
            let at = w.from.max(area.x0);
            if let Some(c) = xs.windows(2).position(|e| (e[0]..e[1]).contains(&at)) {
                rows[r][c].push(w);
            }
        }
        let rows = rows
            .into_iter()
            .map(|r| r.into_iter().map(|mut c| lines_of(&mut c)).collect())
            .collect();
        out.push(Table { page: number, area, rows, columns: xs });
    }
    out
}
