//! Cleans up after wiring: joins wires that go on straight, and sets and removes junctions.
//! Follows KiCad's `SCHEMATIC::CleanUp`.

use crate::drag::on_inside;
use crate::edit::Edit;
use crate::graphics::Pen;
use crate::model::Line;
use crate::motion::set_ends;
use ecad_edit::EditError;
use ecad_geom::{LineStyle, Pt, format_mm};
use ecad_sexpr::NodeId;
use std::collections::{HashMap, HashSet};

/// Lines with the same key lie on one endless line and look the same.
type Key = (bool, [i64; 3], Option<i32>, LineStyle, Option<ecad_geom::Color>);

fn key(l: &Line) -> Key {
    let (x, y) = ((l.to.x - l.from.x) as i64, (l.to.y - l.from.y) as i64);
    let (mut a, mut b) = (x.abs(), y.abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    let sign = if (x, y) < (0, 0) { -1 } else { 1 };
    let (x, y) = (x / a.max(1) * sign, y / a.max(1) * sign);
    let Pen { width, style, color } = l.pen;
    let beside = x * l.from.y as i64 - y * l.from.x as i64;
    (l.is_bus, [x, y, beside], width, style.unwrap_or_default(), color)
}

impl Edit<'_> {
    /// Makes wires and buses neat again after a change, as KiCad does after each. Wires that
    /// lie on each other or go on straight become one, dots appear where three ways meet, and
    /// dots that join nothing go away. What is connected stays the same.
    /// Call it at the end of an edit that added, moved or deleted wires.
    pub fn tidy(&mut self) -> Result<(), EditError> {
        self.page.read(false);
        let page = &*self.page;
        let mut gone: Vec<NodeId> =
            page.lines.iter().filter(|l| l.from == l.to).map(|l| l.node).collect();
        let mut seen = HashSet::new();
        let useless = page.useless_junctions();
        let dots = page.junctions.iter().filter(|j| useless.contains(&j.at) || !seen.insert(j.at));
        gone.extend(dots.map(|j| j.node));
        let mut seen = HashSet::new();
        gone.extend(page.no_connects.iter().filter(|m| !seen.insert(m.at)).map(|m| m.node));
        self.delete(&gone)?;
        self.page.read(false);

        let hidden = self.join_lines()?;
        self.page.read(false);

        let mut dots = self.page.missing_junctions();
        let old: HashSet<Pt> = self.page.junctions.iter().map(|j| j.at).collect();
        dots.extend(hidden);
        dots.sort_by_key(|p| (p.x, p.y));
        dots.dedup();
        self.break_lines(&dots);
        for at in dots.into_iter().filter(|p| !old.contains(p)) {
            let at = format!("(at {} {})", format_mm(at.x), format_mm(at.y));
            self.add(&format!("(junction {at} (diameter 0) (color 0 0 0 0))"))?;
        }
        Ok(())
    }

    /// Breaks wires in two where a dot is, as KiCad does when it sets one. Pins connect to the
    /// ends of wires only.
    fn break_lines(&mut self, dots: &[Pt]) {
        for l in self.page.lines.clone() {
            let mut on: Vec<Pt> =
                dots.iter().copied().filter(|&p| on_inside([l.from, l.to], p)).collect();
            if on.is_empty() {
                continue;
            }
            on.sort_by_key(|&p| (p - l.from).vec().length() as i64);
            on.push(l.to);
            for part in on.windows(2).rev() {
                self.copy_wire(l.node, part[0], part[1]);
            }
            set_ends(&mut self.page.doc, l.node, l.from, on[0]);
        }
    }

    /// Returns where something was joined to the end of a wire that is now inside a longer one.
    /// Without a dot it would only cross there.
    fn join_lines(&mut self) -> Result<Vec<Pt>, EditError> {
        let mut rows: HashMap<Key, Vec<(Pt, Pt, NodeId)>> = HashMap::new();
        for l in &self.page.lines {
            let (a, b) = if (l.to.x, l.to.y) < (l.from.x, l.from.y) {
                (l.to, l.from)
            } else {
                (l.from, l.to)
            };
            rows.entry(key(l)).or_default().push((a, b, l.node));
        }
        rows.retain(|_, row| row.len() > 1);
        let order = |p: Pt| (p.x, p.y);
        let mut touching = HashSet::new();
        for row in rows.values_mut() {
            row.sort_by_key(|(a, b, _)| (order(*a), order(*b)));
            touching.extend(row.iter().flat_map(|(a, b, _)| [*a, *b]));
        }
        let corners = self.page.junctions_at(touching);
        let mut gone = Vec::new();
        let mut longer = Vec::new();
        let mut hidden = Vec::new();
        for row in rows.values() {
            let (mut start, mut end, mut node) = row[0];
            let mut grown = false;
            for &(a, b, n) in &row[1..] {
                if order(a) < order(end) || (a == end && !corners.contains_key(&a)) {
                    gone.push(n);
                    let last = order(end).max(order(b));
                    let inside = |p: &Pt| order(start) < order(*p) && order(*p) < last;
                    hidden.extend([a, b, end].into_iter().filter(inside));
                    if order(b) > order(end) {
                        (end, grown) = (b, true);
                    }
                    continue;
                }
                if grown {
                    longer.push((node, start, end));
                }
                (start, end, node, grown) = (a, b, n, false);
            }
            if grown {
                longer.push((node, start, end));
            }
        }
        for (node, a, b) in longer {
            set_ends(&mut self.page.doc, node, a, b);
        }
        self.delete(&gone)?;
        hidden.retain(|p| corners.get(p) == Some(&true));
        Ok(hidden)
    }
}
