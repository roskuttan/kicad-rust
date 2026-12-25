//! A run of straight lines and arcs, the shape of every track the router works on.

use crate::seg::{Line, box_of, cross, distance, distance_sq, seg};
use ecad_geom::{Arc, Nm, Pt, Rect};
use ecad_poly::angle::{normalized, of, rotated};
use ecad_poly::{Segment, resized, ring_contains};
use ecad_shape::{ArcLine, Shape};

/// How far the straight pieces of an arc may be off.
const ARC_ERROR: Nm = 1000;

/// The arcs a point belongs to. The second is only set where two arcs share the point.
type Marks = [i32; 2];
const NONE: i32 = -1;
const PLAIN: Marks = [NONE; 2];

/// Arcs are kept as straight pieces, together with the arc they came from.
#[derive(Clone, Debug, Default)]
pub struct Chain {
    points: Vec<Pt>,
    /// One per point, or none at all while there are no arcs.
    marks: Vec<Marks>,
    arcs: Vec<ArcLine>,
    closed: bool,
}

/// Whether a point can be within `distance` of a side. A quick look at its box.
fn can_reach(s: &Segment, p: Pt, distance: Nm) -> bool {
    let within = |a: Nm, b: Nm, p: Nm| {
        let (a, b, p, d) = (a as i64, b as i64, p as i64, distance as i64);
        p >= a.min(b) - d && p <= a.max(b) + d
    };
    within(s.a.x, s.b.x, p.x) && within(s.a.y, s.b.y, p.y)
}

/// Where two chains meet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Crossing {
    pub at: Pt,
    /// The numbers of the sides. At a corner that is a side's end, the number of the next side.
    pub ours: usize,
    pub theirs: usize,
    pub our_corner: bool,
    pub their_corner: bool,
}

/// Two chains are the same if they run through the same points.
impl PartialEq for Chain {
    fn eq(&self, other: &Chain) -> bool {
        self.points == other.points
    }
}

impl<const N: usize> From<[Pt; N]> for Chain {
    fn from(points: [Pt; N]) -> Chain {
        points.into_iter().collect()
    }
}

impl FromIterator<Pt> for Chain {
    /// Repeated points are left out.
    fn from_iter<I: IntoIterator<Item = Pt>>(points: I) -> Chain {
        let mut chain = Chain::default();
        points.into_iter().for_each(|p| chain.push(p));
        chain
    }
}

/// The arc from `start` to `end` that keeps to `center`.
pub fn arc_about(center: Pt, start: Pt, end: Pt, clockwise: bool, width: Nm) -> ArcLine {
    let at = |p: Pt| normalized(of((p - center).vec()));
    let turn = normalized(at(end) - at(start)) - if clockwise { 360.0 } else { 0.0 };
    let mid = rotated(start - center, -turn / 2.0) + center;
    ArcLine::new(Arc { start, mid, end }, width)
}

/// In KiCad's sense, which is the other way round on screen.
pub fn is_clockwise(arc: &Arc) -> bool {
    let from_mid = |p: Pt| (p.x as i64 - arc.mid.x as i64, p.y as i64 - arc.mid.y as i64);
    cross(from_mid(arc.end), from_mid(arc.start)) <= 0
}

impl Chain {
    pub fn ring(points: impl IntoIterator<Item = Pt>) -> Chain {
        let mut chain: Chain = points.into_iter().collect();
        chain.set_closed(true);
        chain
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn points(&self) -> &[Pt] {
        &self.points
    }

    pub fn arcs(&self) -> &[ArcLine] {
        &self.arcs
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    pub fn first(&self) -> Pt {
        self.points[0]
    }

    pub fn last(&self) -> Pt {
        self.points[self.points.len() - 1]
    }

    /// The point `i` places from the end, 0 for the last.
    pub fn last_but(&self, i: usize) -> Pt {
        self.points[self.points.len() - 1 - i]
    }

    pub fn clear(&mut self) {
        *self = Chain::default();
    }

    pub fn sides(&self) -> usize {
        if self.closed { self.points.len() } else { self.points.len().saturating_sub(1) }
    }

    pub fn side(&self, i: usize) -> Segment {
        let next = if i + 1 == self.points.len() && self.closed { 0 } else { i + 1 };
        seg(self.points[i], self.points[next])
    }

    pub fn last_side(&self) -> Segment {
        self.side(self.sides() - 1)
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = Segment> + ExactSizeIterator + '_ {
        (0..self.sides()).map(|i| self.side(i))
    }

    pub fn bounds(&self) -> Rect {
        Rect::of(self.points.iter().copied())
    }

    fn mark(&self, i: usize) -> Marks {
        self.marks.get(i).copied().unwrap_or(PLAIN)
    }

    fn is_shared(&self, i: usize) -> bool {
        !self.mark(i).contains(&NONE)
    }

    pub fn on_arc(&self, i: usize) -> bool {
        self.mark(i) != PLAIN
    }

    /// The arc that leaves point `i`, or ends there if none leaves.
    fn arc_index(&self, i: usize) -> i32 {
        let mark = self.mark(i);
        if mark.contains(&NONE) { mark[0] } else { mark[1] }
    }

    pub fn arc_at(&self, i: usize) -> Option<&ArcLine> {
        self.arcs.get(usize::try_from(self.arc_index(i)).ok()?)
    }

    /// Whether a side is part of an arc.
    pub fn is_arc_side(&self, i: usize) -> bool {
        if self.arcs.is_empty() || !self.on_arc(i) {
            return false;
        }
        let next = match i + 1 {
            n if n < self.points.len() => n,
            n if n == self.points.len() && self.closed && self.is_shared(0) => 0,
            _ => return false,
        };
        self.arc_index(i) == self.mark(next)[0]
    }

    pub fn is_arc_start(&self, i: usize) -> bool {
        self.is_arc_side(i)
            && (self.is_shared(i) || self.arc_at(i).is_some_and(|a| a.arc.start == self.points[i]))
    }

    pub fn is_arc_end(&self, i: usize) -> bool {
        let previous = if i == 0 { self.points.len() - 1 } else { i - 1 };
        i < self.points.len()
            && self.is_arc_side(previous)
            && (self.is_shared(i) || self.arc_at(i).is_some_and(|a| a.arc.end == self.points[i]))
    }

    /// Where the line or arc after the one at `i` begins.
    pub fn next_shape(&self, i: usize) -> Option<usize> {
        let last = self.points.len() - 1;
        if i >= last {
            return None;
        }
        if !self.on_arc(i) {
            return if i + 1 == last { self.closed.then_some(last) } else { Some(i + 1) };
        }
        let arc = self.arc_index(i);
        let mut at = i;
        while at < last && self.arc_index(at) == arc {
            at += 1;
        }
        // The last point of the arc is wanted if the first one was its start.
        if at - i > 1 && !self.mark(at).contains(&arc) {
            at -= 1;
        }
        if at == last {
            return (self.closed && !self.is_arc_side(at)).then_some(last);
        }
        Some(at)
    }

    /// The number of lines and arcs.
    pub fn shapes(&self) -> usize {
        if self.points.len() < 2 {
            return 0;
        }
        if self.arcs.is_empty() {
            return self.sides();
        }
        std::iter::successors(Some(0), |&i| self.next_shape(i)).count()
    }

    pub fn set_closed(&mut self, closed: bool) {
        self.closed = closed;
        self.merge_ends();
    }

    fn merge_ends(&mut self) {
        if self.closed {
            if self.points.len() > 1 && self.first() == self.last() {
                let arc = self.arc_index(self.points.len() - 1);
                if arc != NONE {
                    self.marks[0] = [arc, self.marks[0][0]];
                }
                self.points.pop();
                if !self.marks.is_empty() {
                    self.marks.pop();
                }
                self.turn_to_arc_start();
            }
        } else if self.points.len() > 1 && self.is_shared(0) {
            let [first, second] = self.marks[0];
            self.points.push(self.points[0]);
            self.marks.push([first, NONE]);
            self.marks[0] = [second, NONE];
        }
    }

    /// Turns a ring until it does not begin within an arc.
    fn turn_to_arc_start(&mut self) {
        for _ in 0..=self.points.len() {
            if self.points.len() < 2 || self.arc_index(0) == NONE || self.is_arc_start(0) {
                return;
            }
            self.points.rotate_right(1);
            self.marks.rotate_right(1);
        }
    }

    /// Makes room for marks before the first arc is added.
    fn keep_marks(&mut self) {
        self.marks.resize(self.points.len(), PLAIN);
    }

    fn insert_plain(&mut self, i: usize, p: Pt) {
        self.points.insert(i, p);
        if !self.arcs.is_empty() {
            self.marks.insert(i, PLAIN);
        }
    }

    /// Adds a point unless it repeats the last one.
    pub fn push(&mut self, p: Pt) {
        if self.points.last() != Some(&p) {
            self.push_always(p);
        }
    }

    pub fn push_always(&mut self, p: Pt) {
        self.points.push(p);
        if !self.arcs.is_empty() {
            self.marks.push(PLAIN);
        }
    }

    pub fn push_arc(&mut self, arc: &ArcLine) {
        self.append(&Chain::of_arc(arc));
    }

    pub fn of_arc(arc: &ArcLine) -> Chain {
        let mut chain: Chain = arc.points(ARC_ERROR).into_iter().collect();
        if chain.len() > 2 {
            let mut arc = *arc;
            arc.width = 0;
            chain.arcs.push(arc);
            chain.marks = vec![[0, NONE]; chain.len()];
        }
        chain
    }

    pub fn append(&mut self, other: &Chain) {
        let Some(&first) = other.points.first() else { return };
        if self.arcs.is_empty() && other.arcs.is_empty() {
            self.push(first);
            self.points.extend_from_slice(&other.points[1..]);
            self.merge_ends();
            return;
        }
        self.keep_marks();
        let shift = self.arcs.len() as i32;
        let moved = |m: Marks| m.map(|a| if a == NONE { NONE } else { a + shift });
        self.arcs.extend_from_slice(&other.arcs);
        if self.points.last() != Some(&first) {
            self.points.push(first);
            self.marks.push(moved(other.mark(0)));
        } else if other.is_arc_side(0) {
            let mark = self.marks.last_mut().expect("there is a last point");
            let place = if *mark == PLAIN { 0 } else { 1 };
            mark[place] = other.mark(0)[0] + shift;
        }
        self.points.extend_from_slice(&other.points[1..]);
        self.marks.extend(
            (1..other.len())
                .map(|i| if other.arc_index(i) == NONE { PLAIN } else { moved(other.mark(i)) }),
        );
        self.merge_ends();
    }

    /// Turns an arc into plain lines.
    fn forget_arc(&mut self, arc: usize) {
        if arc >= self.arcs.len() {
            return;
        }
        for mark in &mut self.marks {
            for a in mark.iter_mut() {
                *a = match (*a).cmp(&(arc as i32)) {
                    std::cmp::Ordering::Less => *a,
                    std::cmp::Ordering::Equal => NONE,
                    std::cmp::Ordering::Greater => *a - 1,
                };
            }
            if mark[0] == NONE {
                mark.swap(0, 1);
            }
        }
        self.arcs.remove(arc);
        if self.arcs.is_empty() {
            self.marks.clear();
        } else {
            self.check_closing_arc();
        }
    }

    pub fn forget_arcs(&mut self) {
        self.arcs.clear();
        self.marks.clear();
    }

    /// Only a shared first point can carry the closing side of an arc.
    fn check_closing_arc(&mut self) {
        if !self.closed || self.points.len() < 2 || self.is_shared(0) {
            return;
        }
        let last = self.points.len() - 1;
        if let Some(arc) = self.arc_at(last)
            && arc.arc.end != self.last()
        {
            self.forget_arc(self.arc_index(last) as usize);
        }
    }

    /// Whether a piece of an arc still runs along the points it was cut at.
    fn piece_fits(&self, arc: &ArcLine, piece: &ArcLine, from: usize, forward: bool) -> bool {
        const MICRON: f64 = 1000.0;
        let off = |a: &ArcLine, p: Pt| ((p.vec() - a.center.vec()).length() - a.radius).abs();
        let far_end = if forward { piece.arc.end } else { piece.arc.start };
        let (mut arc_off, mut piece_off) = (0f64, 0f64);
        let n = self.points.len();
        let mut i = from;
        for _ in 0..n {
            let p = self.points[i];
            arc_off = arc_off.max(off(arc, p));
            piece_off = piece_off.max(off(piece, p));
            if p == far_end {
                return piece_off <= 2.0 * arc_off + 1.0
                    && (arc_off > MICRON || piece_off <= MICRON);
            }
            i = if forward { (i + 1) % n } else { (i + n - 1) % n };
        }
        false
    }

    /// Cuts the arc at a point. If `shared`, both halves keep the point; otherwise the first
    /// half ends one point earlier.
    fn split_arc(&mut self, i: usize, shared: bool) {
        if (!self.is_shared(i) && self.is_arc_start(i)) || !self.on_arc(i) {
            return;
        }
        if self.is_shared(i) || self.is_arc_end(i) {
            if shared || i == 0 {
                return;
            }
            let first = self.marks[i][0] as usize;
            let whole = self.arcs[first];
            let (start, end) = (whole.arc.start, self.points[i - 1]);
            if end == start || start == whole.arc.end {
                return self.forget_arc(first);
            }
            let piece = arc_about(whole.center, start, end, is_clockwise(&whole.arc), 0);
            self.arcs[first] = piece;
            if !self.piece_fits(&whole, &piece, i - 1, false) {
                return self.forget_arc(first);
            }
            let mark = self.marks[i];
            self.marks[i] = if mark[1] == NONE { PLAIN } else { [mark[1], NONE] };
            return;
        }
        let current = self.arc_index(i);
        let at = current as usize;
        let whole = self.arcs[at];
        if whole.arc.start == whole.arc.end {
            return self.forget_arc(at);
        }
        let clockwise = is_clockwise(&whole.arc);
        let first_end = self.points[if shared { i } else { i - 1 }];
        let first = arc_about(whole.center, whole.arc.start, first_end, clockwise, 0);
        let second = arc_about(whole.center, self.points[i], whole.arc.end, clockwise, 0);
        let on_first_side = !shared && first_end == whole.arc.start;
        let keep_first = shared || (!on_first_side && self.arc_index(i - 1) == current);
        if !self.piece_fits(&whole, &second, i, true)
            || (keep_first
                && !self.piece_fits(&whole, &first, if shared { i } else { i - 1 }, false))
        {
            return self.forget_arc(at);
        }
        if on_first_side {
            let place = self.is_shared(i - 1) as usize;
            self.marks[i - 1][place] = NONE;
            self.arcs[at] = second;
            self.check_closing_arc();
        } else if !shared && self.arc_index(i - 1) != current {
            self.arcs[at] = second;
        } else {
            self.arcs[at] = first;
            self.arcs.insert(at + 1, second);
            let second_from = if shared { i + 1 } else { i };
            let closing = self.is_shared(0);
            for (j, mark) in self.marks.iter_mut().enumerate() {
                let later = j >= second_from;
                if mark[0] > current || (mark[0] == current && (later || (j == 0 && closing))) {
                    mark[0] += 1;
                }
                if mark[1] > current || (mark[1] == current && later) {
                    mark[1] += 1;
                }
            }
            if shared {
                self.marks[i][1] = current + 1;
            }
        }
    }

    /// Moves a point. Arcs it was on become plain lines.
    pub fn set_point(&mut self, i: usize, p: Pt) {
        self.points[i] = p;
        while self.on_arc(i) {
            self.forget_arc(self.mark(i)[0] as usize);
        }
    }

    pub fn insert(&mut self, i: usize, p: Pt) {
        if i == self.points.len() {
            return self.push(p);
        }
        if i > 0 && self.on_arc(i) {
            self.split_arc(i, false);
        }
        if i == 0 && self.closed && self.is_shared(0) {
            self.marks[0] = [self.marks[0][1], NONE];
            self.check_closing_arc();
        }
        self.insert_plain(i, p);
    }

    pub fn remove(&mut self, i: usize) {
        self.remove_range(i, i);
    }

    pub fn pop(&mut self) {
        self.remove(self.points.len() - 1);
    }

    /// Removes the points from `start` to `end`, both included. Arcs are cut there.
    pub fn remove_range(&mut self, mut start: usize, mut end: usize) {
        if self.arcs.is_empty() {
            if start <= end && end < self.points.len() {
                self.points.drain(start..=end);
                self.merge_ends();
            }
            return;
        }
        let closed = self.closed;
        self.set_closed(false);
        if end < self.points.len() && start <= end {
            if !self.is_arc_start(start) && self.on_arc(start) {
                self.split_arc(start, false);
            }
            if self.is_shared(start) {
                start += 1;
            }
            if !self.is_arc_end(end) && self.on_arc(end) && end < self.points.len() - 1 {
                self.split_arc(end + 1, true);
            }
            // A shared point stays.
            if self.is_shared(end) && end > 0 {
                end -= 1;
            }
            if start <= end {
                self.drop_points(start, end);
            }
        }
        self.set_closed(closed);
    }

    fn drop_points(&mut self, start: usize, end: usize) {
        let mut gone = std::collections::BTreeSet::new();
        for i in start..=end {
            let mark = self.mark(i);
            if !self.is_shared(i) {
                gone.extend(mark.into_iter().filter(|&a| a != NONE));
            } else if i == start {
                gone.insert(mark[1]);
            } else if i == end {
                gone.insert(mark[0]);
            }
        }
        // KiCad does not notice that the numbers shift after each one.
        for arc in gone {
            self.forget_arc(arc as usize);
        }
        self.points.drain(start..=end);
        if !self.marks.is_empty() {
            self.marks.drain(start..=end);
        }
    }

    /// Removes the line or arc that starts at or contains point `i`.
    pub fn remove_shape(&mut self, i: usize) {
        if i >= self.points.len() {
            return;
        }
        if !self.on_arc(i) {
            return self.remove(i);
        }
        let arc = self.arc_index(i);
        let (mut start, mut end) = (i, i);
        if !self.is_arc_start(start) {
            while start > 0 && self.arc_index(start - 1) == arc {
                start -= 1;
            }
        }
        if !self.is_arc_end(end) || start == end {
            end = self.next_shape(end).unwrap_or(self.points.len() - 1);
        }
        self.remove_range(start, end);
    }

    /// Puts one point in the place of those from `start` to `end`, both included.
    pub fn replace_with_point(&mut self, start: usize, end: usize, p: Pt) {
        self.remove_range(start, end);
        self.insert(start, p);
    }

    /// Puts another chain in the place of the points from `start` to `end`, both included.
    pub fn replace(&mut self, mut start: usize, end: usize, with: &Chain) {
        let mut new = with.clone();
        let mut end = end as isize;
        if new.is_empty() {
            return self.remove_range(start, end as usize);
        }
        if new.first() == self.points[start] {
            start += 1;
            new.remove(0);
            if new.is_empty() {
                if start as isize <= end {
                    self.remove_range(start, end as usize);
                }
                return;
            }
        }
        if end > 0 && new.last() == self.points[end as usize] {
            end -= 1;
            new.pop();
        }
        if start as isize <= end {
            self.remove_range(start, end as usize);
        }
        if new.is_empty() {
            return;
        }
        if !self.arcs.is_empty() || !new.arcs.is_empty() {
            self.keep_marks();
            let shift = self.arcs.len() as i32;
            let moved = |m: Marks| m.map(|a| if a == NONE { NONE } else { a + shift });
            let marks: Vec<Marks> = (0..new.len()).map(|i| moved(new.mark(i))).collect();
            self.marks.splice(start..start, marks);
            self.arcs.append(&mut new.arcs);
        }
        self.points.splice(start..start, new.points);
    }

    /// The part between two points, both included.
    pub fn slice(&self, start: usize, end: usize) -> Chain {
        let n = self.points.len();
        if start >= n || end >= n || end < start {
            return Chain::default();
        }
        if self.arcs.is_empty() {
            let points = &self.points[start..=end];
            // Between the points, repeated ones are left out.
            return points.iter().copied().collect();
        }
        let mut out = Chain::default();
        let mut at = start;
        if self.is_arc_side(start) && !self.is_arc_start(start) {
            if start == end {
                out.push(self.points[start]);
                return out;
            }
            let arc = self.arc_index(start);
            out.copy_arc_points(self, start, end, arc);
            let whole = self.arcs[arc as usize];
            let clockwise = is_clockwise(&whole.arc);
            let piece = arc_about(whole.center, self.points[start], out.last(), clockwise, 0);
            out.arcs.push(piece);
            at += out.len();
        }
        let first = at;
        while at <= end && at < n {
            let next = self.next_shape(at);
            if self.is_arc_start(at) {
                if (next.is_none() && end != n - 1) || next.is_some_and(|next| next > end) {
                    if at == end {
                        out.push(self.points[at]);
                        return out;
                    }
                    let arc = self.arc_index(at);
                    out.keep_marks();
                    out.copy_arc_points(self, at, end, arc);
                    let whole = self.arcs[arc as usize];
                    let clockwise = is_clockwise(&whole.arc);
                    let to = self.points[end];
                    out.arcs.push(arc_about(whole.center, whole.arc.start, to, clockwise, 0));
                    return out;
                }
                out.push_arc(&self.arcs[self.arc_index(at) as usize]);
            } else {
                if at == first {
                    out.push(self.points[at]);
                }
                let next_is_arc = next.is_some_and(|next| self.is_arc_side(next));
                if !next_is_arc && at < self.sides() && at < end {
                    out.push(self.side(at).b);
                }
            }
            match next {
                Some(next) => at = next,
                None => break,
            }
        }
        out
    }

    /// Copies the points of an arc that will be added next.
    fn copy_arc_points(&mut self, from: &Chain, start: usize, end: usize, arc: i32) {
        let mark = [self.arcs.len() as i32, NONE];
        for i in (start..=end).take_while(|&i| from.arc_index(i) == arc) {
            self.points.push(from.points[i]);
            self.marks.push(mark);
        }
    }

    pub fn tail(&self, start: usize) -> Chain {
        self.slice(start, self.points.len() - 1)
    }

    /// The chain read from its other end.
    pub fn reversed(&self) -> Chain {
        let mut out = self.clone();
        out.points.reverse();
        if !self.arcs.is_empty() {
            let last = self.arcs.len() as i32 - 1;
            out.marks.reverse();
            out.arcs = self.arcs.iter().rev().map(ArcLine::reversed).collect();
            for mark in &mut out.marks {
                *mark = mark.map(|a| if a == NONE { NONE } else { last - a });
                if mark[1] != NONE {
                    mark.swap(0, 1);
                }
            }
        }
        out
    }

    /// The area within a closed chain.
    pub fn area(&self) -> f64 {
        if !self.closed {
            return 0.0;
        }
        let Some(&last) = self.points.last() else { return 0.0 };
        let mut before = last.vec();
        let mut area = 0.0;
        for p in self.points.iter().map(|p| p.vec()) {
            area += (before.x + p.x) * (before.y - p.y);
            before = p;
        }
        (area * 0.5).abs()
    }

    pub fn length(&self) -> i64 {
        let straight = (0..self.sides()).filter(|&i| !self.is_arc_side(i));
        let mut sum: i64 = straight.map(|i| self.side(i).length() as i64).sum();
        for arc in &self.arcs {
            sum = (sum as f64 + arc.length()) as i64;
        }
        sum
    }

    pub fn find(&self, p: Pt) -> Option<usize> {
        self.points.iter().position(|&q| q == p)
    }

    /// The first side within `distance` of a point.
    pub fn find_side(&self, p: Pt, distance: Nm) -> Option<usize> {
        self.iter().position(|s| s.distance_to(p) <= distance)
    }

    /// Adds a corner where a side passes through a point, and gives its number. `exact` keeps to
    /// a corner that is there already.
    pub fn split(&mut self, p: Pt, exact: bool) -> Option<usize> {
        let found = self.find(p);
        if exact && found.is_some() {
            return found;
        }
        let mut best = None;
        let mut nearest = 2;
        for (i, s) in self.iter().enumerate().filter(|(_, s)| can_reach(s, p, 2)) {
            let d = s.distance_to(p);
            if d < nearest && s.a != p && s.b != p {
                nearest = d;
                if found.is_none_or(|found| i < found) {
                    best = Some(i);
                }
            }
        }
        let at = best.or(found)?;
        if self.points[at] == p {
            return Some(at);
        }
        let new = at + 1;
        if self.is_arc_side(at) {
            let mark = [self.arc_index(at), NONE];
            self.points.insert(new, p);
            self.marks.insert(new, mark);
            self.split_arc(new, true);
        } else {
            self.insert(new, p);
        }
        Some(new)
    }

    /// The parts before, between and after the points nearest to `start` and `end`.
    pub fn split_between(&self, start: Pt, end: Pt) -> [Chain; 3] {
        let to = self.nearest(end, false);
        let from = self.nearest(start, false);
        let mut l = self.clone();
        l.split(to, true);
        l.split(from, true);
        let ends = |l: &Chain| (l.find(from).unwrap_or(0), l.find(to).unwrap_or(0));
        let (mut i, mut j) = ends(&l);
        if i > j {
            l = l.reversed();
            (i, j) = ends(&l);
        }
        [l.slice(0, i), l.slice(i, j), l.tail(j)]
    }

    pub fn nearest_side(&self, p: Pt) -> usize {
        let mut best = (Nm::MAX, 0);
        for (i, s) in self.iter().enumerate() {
            let d = s.distance_to(p);
            if d < best.0 {
                best = (d, i);
            }
        }
        best.1
    }

    /// The nearest point. Unless `within_arcs`, a point on an arc becomes the arc's nearer end.
    pub fn nearest(&self, p: Pt, within_arcs: bool) -> Pt {
        if self.points.is_empty() {
            return Pt::default();
        }
        if self.points.len() == 1 {
            return self.points[0];
        }
        let mut i = self.nearest_side(p);
        if !within_arcs && i > 0 && self.is_arc_side(i) {
            let s = self.side(i);
            if distance(s.a, p) > distance(s.b, p) {
                i += 1;
            }
            if self.is_arc_start(i) || self.is_arc_end(i) {
                return self.points[i];
            }
            let Some(arc) = self.arc_at(i) else { return self.points[i] };
            let Arc { start, end, .. } = arc.arc;
            return if distance(start, p) > distance(end, p) { end } else { start };
        }
        self.side(i).nearest(p)
    }

    /// The smallest distance from a corner to an endless line.
    pub fn distance_to_line(&self, line: &Segment) -> Nm {
        self.points.iter().map(|&p| line.line_distance(p)).min().unwrap_or(Nm::MAX)
    }

    /// Whether a closed chain contains a point.
    pub fn contains(&self, p: Pt) -> bool {
        self.closed && ring_contains(&self.points, p)
    }

    /// Whether a point is on a side, give or take `accuracy` nm.
    pub fn has_on_edge(&self, p: Pt, accuracy: Nm) -> bool {
        self.edge_with(p, accuracy).is_some()
    }

    pub fn edge_with(&self, p: Pt, accuracy: Nm) -> Option<usize> {
        let limit = (accuracy as i64 + 1).pow(2);
        if let [only] = self.points[..] {
            return (distance_sq(only, p) <= limit).then_some(0);
        }
        let is_near = |s: &Segment| can_reach(s, p, accuracy + 1);
        self.iter()
            .position(|s| is_near(&s) && (s.a == p || s.b == p || s.distance_sq_to(p) <= limit))
    }

    /// The length up to a point: on side `side` if that is given, or else on the first side the
    /// point lies on.
    pub fn length_to(&self, p: Pt, side: Option<usize>) -> Option<Nm> {
        let last = self.sides().checked_sub(1)?;
        let mut sum: Nm = 0;
        for (i, s) in self.iter().enumerate() {
            let here = match side {
                Some(side) => i == side.min(last) && side <= last + 1,
                None => s.has(p),
            };
            if here {
                return Some(sum.wrapping_add(distance(s.a, p)));
            }
            sum = sum.wrapping_add(s.length());
        }
        None
    }

    /// The point a distance along the chain.
    pub fn point_along(&self, length: Nm) -> Pt {
        let mut sum: Nm = 0;
        if length == 0 {
            return self.first();
        }
        for s in self.iter() {
            let l = s.length();
            if sum + l >= length {
                return s.a + resized(s.b - s.a, length - sum);
            }
            sum += l;
        }
        self.last()
    }

    /// Where the sides cross a segment, starting at its beginning.
    pub fn meets(&self, other: &Segment) -> Vec<(usize, Pt)> {
        let mut out: Vec<(usize, Pt)> =
            self.iter().enumerate().filter_map(|(i, s)| Some((i, s.meet(other)?))).collect();
        out.sort_by_key(|&(_, p)| distance_sq(other.a, p));
        out
    }

    pub fn is_crossed_by(&self, other: &Segment) -> bool {
        self.iter().any(|s| s.crosses(other))
    }

    /// Where two chains meet, in the order of our sides and then from left to right. A side
    /// that runs along another one gives the ends of the common part.
    pub fn crossings(&self, other: &Chain) -> Vec<Crossing> {
        let mut out = Vec::new();
        if self.sides() == 0 || other.sides() == 0 {
            return out;
        }
        let bounds = other.bounds();
        let mut near: Vec<(Nm, usize, Segment)> = Vec::new();
        for (i, a) in self.iter().enumerate() {
            let reach = box_of(a.a, a.b);
            if !reach.touches(&bounds) {
                continue;
            }
            near.clear();
            for (j, b) in other.iter().enumerate() {
                if box_of(b.a, b.b).touches(&reach) {
                    near.push((b.a.x.min(b.b.x), j, b));
                }
            }
            near.sort_by_key(|n| n.0);
            for &(_, j, b) in &near {
                cross_sides((i, &a), (j, &b), &mut out);
            }
        }
        out
    }

    /// The first place where the chain meets itself.
    pub fn self_crossing(&self) -> Option<Pt> {
        let n = self.sides();
        let reach: Vec<Rect> = self.iter().map(|s| box_of(s.a, s.b)).collect();
        for i in 0..n {
            let near = reach[i].grown(2);
            let a = self.side(i);
            let others = reach.iter().enumerate().skip(i + 1);
            for j in others.filter(|(_, r)| near.touches(r)).map(|(j, _)| j) {
                let b = self.side(j);
                if i + 1 != j && a.has(b.a) {
                    return Some(b.a);
                }
                if a.has(b.b) && !(self.closed && i == 0 && j == n - 1) {
                    return Some(b.b);
                }
                if let Some(p) = a.meet_inside(&b) {
                    return Some(p);
                }
            }
        }
        None
    }

    /// The corners, with the points of arcs as if they were corners.
    pub fn without_arcs(&self) -> Chain {
        Chain { points: self.points.clone(), closed: self.closed, ..Chain::default() }
    }

    /// Leaves out repeated points, except where different arcs meet.
    pub fn drop_repeated(&mut self) {
        if self.points.len() < 3 {
            return;
        }
        if self.points.len() == 3 {
            if self.points[0] == self.points[1] || self.points[1] == self.points[2] {
                self.remove(1);
            }
            return;
        }
        if self.arcs.is_empty() {
            return self.points.dedup();
        }
        let (mut points, mut marks) = (Vec::new(), Vec::new());
        let mut i = 0;
        while i < self.points.len() {
            let mut j = i + 1;
            while j < self.points.len()
                && self.points[i] == self.points[j]
                && (self.marks[i] == self.marks[j]
                    || self.marks[i] == PLAIN
                    || self.marks[j] == PLAIN)
            {
                j += 1;
            }
            points.push(self.points[i]);
            marks.push(if self.marks[i] == PLAIN { self.marks[j - 1] } else { self.marks[i] });
            i = j;
        }
        (self.points, self.marks) = (points, marks);
    }

    /// Leaves out corners that are within `tolerance` of the line between their neighbours.
    pub fn simplify(&mut self, tolerance: Nm) {
        let n = self.points.len();
        if n < 3 {
            return;
        }
        let mut keep: Vec<usize> = Vec::with_capacity(n);
        let mut start = 0;
        while start < n {
            keep.push(start);
            if !self.closed && start == n - 2 {
                break;
            }
            let mut end = (start + 2) % n;
            while end != start && (end > start || self.closed) {
                let line = seg(self.points[start], self.points[end]);
                let mut test = (start + 1) % n;
                while test != end
                    && self.mark(test)[0] == NONE
                    && line.hits(self.points[test], tolerance)
                {
                    test = (test + 1) % n;
                }
                if test != end {
                    break;
                }
                end = (end + 1) % n;
            }
            if end == (start + 2) % n {
                start += 1;
            } else {
                let next = (end + n - 1) % n;
                if next <= start {
                    break;
                }
                start = next;
            }
        }
        let last = n - 1;
        if keep.len() == 1 {
            keep.push(last);
        }
        if !self.closed && self.points[last] != self.points[keep[keep.len() - 1]] {
            keep.push(last);
        }
        self.keep_only(&keep);
    }

    fn keep_only(&mut self, keep: &[usize]) {
        if keep.len() == self.points.len() {
            return;
        }
        self.points = keep.iter().map(|&i| self.points[i]).collect();
        if !self.marks.is_empty() {
            self.marks = keep.iter().map(|&i| self.marks[i]).collect();
        }
    }

    /// Leaves out repeated points and corners that turn by nothing, with the rule that the
    /// router's optimizer relies on.
    pub fn tidy(&mut self) {
        let before = self.points.len();
        self.drop_repeated();
        if before <= 3 {
            return;
        }
        let n = self.points.len();
        let plain = |i: usize| self.mark(i) == PLAIN;
        let p = &self.points;
        let mut keep: Vec<usize> = Vec::with_capacity(n);
        let mut i = 0;
        let mut done = false;
        while i + 2 < n {
            let mut end = i;
            if plain(i) && plain(i + 1) {
                while end + 2 < n {
                    let line = seg(p[i], p[end + 2]);
                    if line.line_distance(p[end + 1]) > 1 && !line.in_line(&seg(p[i], p[end + 1])) {
                        break;
                    }
                    end += 1;
                }
            }
            keep.push(i);
            i = end;
            if end + 2 == n {
                keep.push(n - 1);
                done = true;
                break;
            }
            i += 1;
        }
        if !done {
            if n > 1 {
                keep.push(n - 2);
            }
            keep.push(n - 1);
        }
        self.keep_only(&keep);
    }

    pub fn tidied(mut self) -> Chain {
        self.tidy();
        self
    }

    /// Whether two chains cover the same way, whatever corners they have on straight parts.
    pub fn same_way(&self, other: &Chain) -> bool {
        let plain = |c: &Chain| {
            let mut c = c.clone();
            c.simplify(0);
            c.points
        };
        plain(self) == plain(other)
    }

    fn straight_sides(&self) -> impl Iterator<Item = Segment> + '_ {
        self.iter().enumerate().filter(|(i, _)| !self.is_arc_side(*i)).map(|(_, s)| s)
    }

    /// Whether the line, drawn with no width, is closer to a shape than `clearance`.
    pub fn touches(&self, shape: &Shape, clearance: Nm) -> bool {
        let is_near = |line| shape.touches(&Shape::Track { line, width: 0 }, clearance);
        // KiCad takes the corners on arcs for real ones here.
        if self.arcs.is_empty() || matches!(shape, Shape::Circle { .. } | Shape::Rect(_)) {
            return self.iter().any(is_near);
        }
        let mut arcs = self.arcs.iter().map(|a| Shape::Arc(*a));
        self.straight_sides().any(is_near) || arcs.any(|a| shape.touches(&a, clearance))
    }

    /// Whether another line is closer than `clearance`. Both are drawn with no width.
    pub fn is_near(&self, other: &Chain, clearance: Nm) -> bool {
        let near = other.bounds().grown(clearance.max(0));
        let is_near = |a: Segment| {
            box_of(a.a, a.b).touches(&near)
                && other.straight_sides().any(|b| a.touches(&b, clearance))
        };
        self.straight_sides().any(is_near)
            || self.arcs.iter().any(|a| other.touches(&Shape::Arc(*a), clearance))
            || other.arcs.iter().any(|a| self.touches(&Shape::Arc(*a), clearance))
    }
}

fn cross_sides((i, a): (usize, &Segment), (j, b): (usize, &Segment), out: &mut Vec<Crossing>) {
    let mut found =
        Crossing { at: a.a, ours: i, theirs: j, our_corner: false, their_corner: false };
    if !a.in_line(b) {
        if let Some(at) = a.meet(b) {
            out.push(Crossing {
                at,
                ours: i + (at == a.b) as usize,
                theirs: j + (at == b.b) as usize,
                our_corner: at == a.a || at == a.b,
                their_corner: at == b.a || at == b.b,
            });
        }
        return;
    }
    // KiCad carries the numbers and flags on from one to the next.
    let mut push = |found: &Crossing| out.push(*found);
    if a.has(b.a) {
        found.at = b.a;
        found.their_corner = true;
        push(&found);
    }
    if a.has(b.b) {
        found.at = b.b;
        found.theirs += 1;
        found.their_corner = true;
        push(&found);
    }
    if b.has(a.a) {
        found.at = a.a;
        found.our_corner = true;
        push(&found);
    }
    if b.has(a.b) {
        found.at = a.b;
        found.ours += 1;
        found.our_corner = true;
        push(&found);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_geom::pt;

    fn stairs() -> Chain {
        Chain::from([pt(0, 0), pt(1000, 0), pt(2000, 1000), pt(2000, 5000)])
    }

    /// A line, a quarter circle and a line.
    fn bend() -> Chain {
        let mut c = Chain::from([pt(0, 0), pt(1_000_000, 0)]);
        c.push_arc(&arc_about(
            pt(1_000_000, 1_000_000),
            pt(1_000_000, 0),
            pt(2_000_000, 1_000_000),
            false,
            0,
        ));
        c.push(pt(2_000_000, 3_000_000));
        c
    }

    #[test]
    fn plain_chains() {
        let c = stairs();
        assert_eq!((c.sides(), c.shapes()), (3, 3));
        assert_eq!(c.length(), 1000 + 1414 + 4000);
        assert_eq!(c.reversed().reversed(), c);
        assert_eq!(c.find(pt(2000, 1000)), Some(2));
        assert_eq!(c.length_to(pt(2000, 2000), None), Some(3414));
        let mut d = c.clone();
        assert_eq!(d.split(pt(500, 0), false), Some(1));
        assert_eq!(d.len(), 5);
        d.tidy();
        assert_eq!(d, c);
        let [pre, mid, post] = c.split_between(pt(500, 10), pt(2010, 3000));
        assert_eq!(pre.points(), [pt(0, 0), pt(500, 0)]);
        assert_eq!(mid.points(), [pt(500, 0), pt(1000, 0), pt(2000, 1000), pt(2000, 3000)]);
        assert_eq!(post.points(), [pt(2000, 3000), pt(2000, 5000)]);
    }

    #[test]
    fn arcs_are_cut_and_kept() {
        let c = bend();
        assert_eq!((c.shapes(), c.arcs().len()), (3, 1));
        assert!((c.length() - 3_000_000 - 1_570_796).abs() < 3);
        let start = c.next_shape(0).unwrap();
        let end = c.next_shape(start).unwrap();
        assert!(c.is_arc_start(start) && c.is_arc_end(end) && end > start + 3);
        let part = c.slice(0, start + 2);
        assert_eq!((part.shapes(), part.arcs().len(), part.len()), (2, 1, start + 3));
        let part = c.tail(start + 2);
        assert_eq!((part.shapes(), part.arcs().len()), (2, 1));
        let mut moved = c.clone();
        moved.set_point(start + 2, pt(5, 5));
        assert_eq!(moved.arcs().len(), 0);
        let mut cut = c.clone();
        cut.remove_shape(start + 1);
        assert_eq!(cut.arcs().len(), 0);
        assert_eq!(cut.points(), [pt(0, 0), pt(2_000_000, 3_000_000)]);
        let back = c.reversed();
        assert_eq!(back.reversed(), c);
        assert_eq!(back.shapes(), 3);
    }

    #[test]
    fn crossings_of_a_ring() {
        let ring = Chain::ring([pt(0, 0), pt(100, 0), pt(100, 100), pt(0, 100)]);
        let line = Chain::from([pt(-50, 50), pt(150, 50)]);
        let found: Vec<_> = ring.crossings(&line).iter().map(|c| (c.ours, c.at)).collect();
        assert_eq!(found, [(1, pt(100, 50)), (3, pt(0, 50))]);
        assert!(ring.contains(pt(5, 5)) && !ring.contains(pt(105, 5)));
        assert_eq!(ring.self_crossing(), None);
    }
}
