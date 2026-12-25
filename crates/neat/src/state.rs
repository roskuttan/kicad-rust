//! Moves groups and draws wires anew as long as the page gets easier to read.

use crate::grid::{Cells, Cost, FORK, Grid, Target, Tree, cut, price_of, tree_of};
use crate::model::{Cell, Group, Model, STEP, WAYS, moved};
use crate::picture::{What, overlap};
use ecad_geom::{MM, Nm, Rect, pt};

/// For each step away from where a thing was, so that people find their way on the page again.
/// Large parts count more, as people look for those.
const STAY: i32 = 1;
/// For leaving a note that is beside it.
const NOTE: i32 = 40;
/// For leaving a row.
const ROW: i32 = 24;
/// For two bodies with hardly any room between them.
const CLOSE: i32 = 16;
/// A change has to be worth it.
const WORTH: i32 = 6;
/// The same for wires that only get another way.
const WORTH_WIRE: i32 = 8;
/// How far things may go, in steps.
const FAR: i32 = 16;
/// How often every group gets its turn.
const ROUNDS: usize = 6;
/// Nets with more ends are only mended, not drawn anew.
const MANY: usize = 10;
/// The edge of the paper that stays empty.
const MARGIN: Nm = 10 * MM;

pub struct State {
    pub model: Model,
    pub trees: Vec<Tree>,
    /// Whether the wires of a joint differ from those in the file.
    pub changed: Vec<bool>,
    grid: Grid,
    areas: Vec<Rect>,
    homes: Vec<Rect>,
    /// The groups that each joint ends on, and which of their ends.
    ends: Vec<Vec<(u32, u32)>>,
    joints: Vec<Vec<usize>>,
    /// Whether a free text is beside a group.
    noted: Vec<bool>,
}

/// What a move did, to take it back.
struct Before {
    by: Vec<(usize, Cell)>,
    trees: Vec<(usize, Tree, bool)>,
}

impl State {
    pub fn new(model: Model) -> State {
        let mut grid = Grid::new(model.origin, model.size);
        for l in &model.fixed_lines {
            grid.put_line(*l);
        }
        for g in &model.groups {
            for r in &g.rooms {
                grid.put_room(r.what, r.area, 1);
            }
            for e in &g.ends {
                grid.put_end(e.at, e.joint);
            }
        }
        // Wires that have to be drawn anew come last, around those that stay.
        let mut trees: Vec<Tree> = Vec::new();
        for (j, joint) in model.joints.iter().enumerate() {
            let tree =
                if joint.redo && !joint.frozen { Tree::default() } else { tree_of(&joint.lines) };
            grid.put_tree(&tree, j);
            trees.push(tree);
        }
        for (k, r) in model.rule_areas.iter().enumerate() {
            grid.put_rule_area(k, *r);
        }
        let allowed = model.joints.iter().map(|j| grid.areas_of(&tree_of(&j.lines))).collect();
        grid.allowed = allowed;
        let areas: Vec<Rect> = model.groups.iter().map(Group::area).collect();
        let changed = vec![false; model.joints.len()];
        let mut ends = vec![Vec::new(); model.joints.len()];
        let mut joints = Vec::with_capacity(model.groups.len());
        for (g, group) in model.groups.iter().enumerate() {
            let mut own = Vec::new();
            for (k, e) in group.ends.iter().enumerate() {
                if let Some(j) = e.joint {
                    ends[j].push((g as u32, k as u32));
                    own.push(j);
                }
            }
            own.sort_unstable();
            own.dedup();
            joints.push(own);
        }
        let notes: Vec<Rect> = model
            .groups
            .iter()
            .flat_map(|g| &g.rooms)
            .filter(|r| r.what == What::Note)
            .map(|r| r.area.grown(2 * STEP))
            .collect();
        // The bare page of a part, without its texts.
        let noted = model
            .groups
            .iter()
            .map(|g| {
                let mut core = g
                    .rooms
                    .iter()
                    .filter(|r| matches!(r.what, What::Body | What::Pin | What::Label));
                !g.light && core.any(|r| notes.iter().any(|n| n.touches(&r.area)))
            })
            .collect();
        State { homes: areas.clone(), areas, changed, grid, trees, ends, joints, noted, model }
    }

    pub fn targets(&self, j: usize) -> Vec<Target> {
        let end = |&(g, k): &(u32, u32)| self.model.groups[g as usize].ends[k as usize];
        self.ends[j].iter().map(end).map(|e| (e.at, e.out)).collect()
    }

    fn joints_of(&self, set: &[usize]) -> Vec<usize> {
        let mut all: Vec<usize> = set.iter().flat_map(|&g| &self.joints[g]).copied().collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    fn cost_of(&self, joints: &[usize]) -> Cost {
        let mut sum = Cost::default();
        for &j in joints {
            sum += self.grid.cost(&self.trees[j], &self.targets(j), j);
        }
        sum
    }

    /// What is wrong with the places of these groups: what they lie on, and how far they went.
    fn place_cost(&self, set: &[usize], joints: &[usize]) -> i32 {
        let mut sum = 0;
        for &g in set {
            let group = &self.model.groups[g];
            for r in &group.rooms {
                sum += self.grid.wires_in(r.what, r.area, joints);
            }
            for (o, other) in self.model.groups.iter().enumerate() {
                if set.contains(&o) || !self.areas[g].touches(&self.areas[o]) {
                    continue;
                }
                sum += clash(group, other);
            }
            sum += (group.by.x.abs() + group.by.y.abs()) * (STAY + group.ends.len() as i32 / 6);
            sum += if self.noted[g] && group.by != Cell::default() { NOTE } else { 0 };
            sum += if group.rows[0] && group.by.x != 0 { ROW } else { 0 };
            sum += if group.rows[1] && group.by.y != 0 { ROW } else { 0 };
        }
        sum
    }

    fn lift(&mut self, g: usize) {
        for r in &self.model.groups[g].rooms {
            self.grid.put_room(r.what, r.area, -1);
        }
        for e in &self.model.groups[g].ends {
            self.grid.lift_end(e.at);
        }
    }

    fn put(&mut self, g: usize) {
        for r in &self.model.groups[g].rooms {
            self.grid.put_room(r.what, r.area, 1);
        }
        for e in &self.model.groups[g].ends {
            self.grid.put_end(e.at, e.joint);
        }
    }

    fn shift(&mut self, g: usize, by: Cell) {
        let to = pt(by.x * STEP, by.y * STEP);
        let group = &mut self.model.groups[g];
        group.by = group.by + by;
        for r in &mut group.rooms {
            r.area = moved(r.area, to);
        }
        for e in &mut group.ends {
            e.at = e.at + by;
        }
        self.areas[g] = moved(self.areas[g], to);
    }

    /// Whether a group may be there at all: on the paper, and inside the same drawn frames.
    fn may_be(&self, g: usize) -> bool {
        let (group, area) = (&self.model.groups[g], self.areas[g]);
        let far = group.by.x.abs() > FAR || group.by.y.abs() > FAR;
        let paper = self.model.paper.grown(-MARGIN);
        let inside = |f: &Rect, r: &Rect| r.is_empty() || (f.contains(r.min) && f.contains(r.max));
        if far || (!inside(&paper, &area) && inside(&paper, &self.homes[g])) {
            return false;
        }
        // Ends must not come into rule areas or leave them.
        let by = pt(group.by.x * STEP, group.by.y * STEP);
        for r in &self.model.rule_areas {
            let moves = |e: &crate::model::End| {
                let at = self.model.place(e.at);
                r.contains(at) != r.contains(at - by)
            };
            if group.ends.iter().any(moves) {
                return false;
            }
        }
        let near = |i: usize| group.frames.contains(&i);
        self.model.frames.iter().enumerate().all(|(i, f)| match near(i) {
            true => inside(f, &area),
            false => !f.touches(&area) || f.touches(&self.homes[g]),
        })
    }

    fn undo(&mut self, before: Before) {
        for (j, ..) in &before.trees {
            let tree = std::mem::take(&mut self.trees[*j]);
            self.grid.lift_tree(&tree, *j);
        }
        for &(g, _) in &before.by {
            self.lift(g);
        }
        for (g, by) in before.by {
            self.shift(g, by - self.model.groups[g].by);
            self.put(g);
        }
        for (j, tree, changed) in before.trees {
            self.grid.put_tree(&tree, j);
            self.trees[j] = tree;
            self.changed[j] = changed;
        }
    }

    /// Moves groups with their wires. Gives how much worse the page is then, or `None` if they
    /// cannot be there or it is not worth it, and what it takes to undo it. `hope` is the most
    /// that can get better.
    fn go(&mut self, set: &[usize], by: Cell, hope: i32) -> Option<(i32, Before)> {
        let joints = self.joints_of(set);
        let old = self.cost_of(&joints);
        let old_place = self.place_cost(set, &joints);
        let mut before = Before { by: Vec::new(), trees: Vec::new() };
        for &j in &joints {
            let tree = std::mem::take(&mut self.trees[j]);
            self.grid.lift_tree(&tree, j);
            before.trees.push((j, tree, self.changed[j]));
        }
        for &g in set {
            before.by.push((g, self.model.groups[g].by));
            self.lift(g);
        }
        for &g in set {
            self.shift(g, by);
        }
        let fits = set.iter().all(|&g| {
            self.may_be(g)
                && self.model.groups[g].ends.iter().all(|e| self.grid.is_free(e.at, e.joint))
        });
        for &g in set {
            self.put(g);
        }
        // Better wires alone cannot make up for a place that is much worse.
        let place = if fits { self.place_cost(set, &joints) } else { i32::MAX };
        let done = (fits && place <= hope.saturating_sub(WORTH)).then(|| {
            for i in 0..before.trees.len() {
                let (j, old, _) = &before.trees[i];
                let (j, old) = (*j, old.clone());
                let tree = self.follow(j, &old, set, by)?;
                self.grid.put_tree(&tree, j);
                self.trees[j] = tree;
                self.changed[j] = true;
            }
            Some(())
        });
        if done.flatten().is_none() {
            self.undo(before);
            return None;
        }
        let new = self.cost_of(&joints);
        let worse = place - old_place + new.trouble() - old.trouble();
        // Shorter wires are no reason to move, but longer ones are one to stay.
        Some((worse + (new.length - old.length).max(0), before))
    }

    /// The wires of a net after some of its ends moved.
    fn follow(&mut self, j: usize, old: &Tree, set: &[usize], by: Cell) -> Option<Tree> {
        if self.model.joints[j].frozen {
            return None;
        }
        let targets = self.targets(j);
        let went: Vec<Cell> = set
            .iter()
            .flat_map(|&g| &self.model.groups[g].ends)
            .filter(|e| e.joint == Some(j))
            .map(|e| e.at)
            .collect();
        if went.len() == targets.len() {
            // All of it moved.
            let tree: Tree = old.iter().map(|(c, w)| (*c + by, *w)).collect();
            if self.grid.fits(&tree, j) {
                return Some(tree);
            }
        }
        let stay: Cells = targets.iter().map(|t| t.0).filter(|c| !went.contains(c)).collect();
        let mut mended = old.clone();
        for &c in &went {
            cut(&mut mended, c - by, &stay);
        }
        // What is left may lie where a moved end or the new wire of another net is by now.
        let mended = self.grid.connect(&mut mended, &targets, j).map(|()| mended);
        let mended = mended.filter(|t| self.grid.fits(t, j));
        let cost = |s: &State, t: &Option<Tree>| {
            t.as_ref().map_or(i32::MAX, |t| s.grid.cost(t, &targets, j).all())
        };
        let simple =
            mended.as_ref().is_some_and(|t| self.grid.cost(t, &targets, j).trouble() < WORTH);
        let fresh = if targets.len() <= MANY && !simple { self.fresh(j, &targets) } else { None };
        if cost(self, &fresh) < cost(self, &mended) { fresh } else { mended }
    }

    fn fresh(&mut self, j: usize, targets: &[Target]) -> Option<Tree> {
        let mut tree = Tree::default();
        self.grid.connect(&mut tree, targets, j)?;
        self.grid.fits(&tree, j).then_some(tree)
    }

    /// Draws the wires that must be drawn anew. Gives the joints for which there is no way.
    pub fn draw_missing(&mut self) -> Vec<usize> {
        let mut lost = Vec::new();
        self.grid.wide = true;
        for j in 0..self.trees.len() {
            if !self.model.joints[j].redo || self.model.joints[j].frozen {
                continue;
            }
            let targets = self.targets(j);
            match self.fresh(j, &targets) {
                Some(tree) => {
                    self.grid.put_tree(&tree, j);
                    self.trees[j] = tree;
                    self.changed[j] = true;
                }
                None => lost.push(j),
            }
        }
        self.grid.wide = false;
        lost
    }

    /// What another place for a group could make better about its wires.
    fn trouble_at(&self, g: usize) -> i32 {
        let mut sum = 0;
        for &j in &self.joints[g] {
            let targets = self.targets(j);
            let all = self.grid.cost(&self.trees[j], &targets, j).trouble();
            if all == 0 {
                continue;
            }
            // With three ends, there has to be a fork somewhere.
            let forks = (targets.len() as i32 - 2).max(0) * FORK;
            if targets.len() <= 4 {
                sum += (all - forks).max(0);
                continue;
            }
            let own = |c: &Cell| {
                self.model.groups[g].ends.iter().any(|e| e.joint == Some(j) && e.at == *c)
            };
            let others: Cells = targets.iter().map(|t| t.0).filter(|c| !own(c)).collect();
            let mut rest = self.trees[j].clone();
            for (c, _) in targets.iter().filter(|t| own(&t.0)) {
                cut(&mut rest, *c, &others);
            }
            let left: Vec<Target> = targets.iter().filter(|t| !own(&t.0)).copied().collect();
            sum += (all - self.grid.cost(&rest, &left, j).trouble() - FORK).max(0);
        }
        sum
    }

    /// Light things that hang on nothing but these groups.
    fn riders(&self, g: usize) -> Vec<usize> {
        let mut set = vec![g];
        for j in self.joints_of(&[g]) {
            let on: Vec<usize> = self.ends[j].iter().map(|e| e.0 as usize).collect();
            if on
                .iter()
                .all(|&o| o == g || (self.model.groups[o].light && !self.model.groups[o].fixed))
            {
                set.extend(on.into_iter().filter(|o| *o != g));
            }
        }
        set.sort_unstable();
        set.dedup();
        set
    }

    /// Moves worth trying for a group.
    fn ideas(&self, g: usize, costs: bool) -> Vec<Cell> {
        let group = &self.model.groups[g];
        let mut out: Vec<Cell> = Vec::new();
        // Onto one line with what it is connected to.
        for e in &group.ends {
            let Some(j) = e.joint else { continue };
            let mut others: Vec<Cell> = self
                .targets(j)
                .into_iter()
                .map(|t| t.0)
                .filter(|c| group.ends.iter().all(|e| e.at != *c))
                .collect();
            others.sort_by_key(|c| ((c.x - e.at.x).abs() + (c.y - e.at.y).abs(), *c));
            for c in others.into_iter().take(4) {
                let d = c - e.at;
                out.extend([Cell { x: d.x, y: 0 }, Cell { x: 0, y: d.y }]);
                // Ground belongs right below its pin.
                let way = self.ends[j].iter().find_map(|&(g, k)| {
                    let e = self.model.groups[g as usize].ends[k as usize];
                    e.out.filter(|_| e.at == c && !self.model.groups[g as usize].light)
                });
                if let Some(w) = way.filter(|_| group.light) {
                    let near = |k: i32| Cell { x: d.x + WAYS[w].x * k, y: d.y + WAYS[w].y * k };
                    out.extend([near(1), near(2)]);
                }
            }
        }
        let far = if costs { 6 } else { 1 };
        for w in WAYS {
            out.extend((1..=far).map(|k| Cell { x: w.x * k, y: w.y * k }));
        }
        out.retain(|d| *d != Cell::default() && d.x.abs() <= FAR && d.y.abs() <= FAR);
        out.sort_by_key(|d| (d.x.abs() + d.y.abs(), *d));
        out.dedup();
        out
    }

    pub fn improve(&mut self) {
        let mut quiet = vec![false; self.model.groups.len()];
        for _ in 0..ROUNDS {
            let mut moved = false;
            self.improve_wires();
            for g in 0..self.model.groups.len() {
                if self.model.groups[g].fixed || quiet[g] {
                    continue;
                }
                let bad = self.place_cost(&[g], &self.joints_of(&[g]));
                let hope = bad + self.trouble_at(g);
                if hope < WORTH {
                    quiet[g] = true;
                    continue;
                }
                let alone = vec![g];
                let with = if self.model.groups[g].light { alone.clone() } else { self.riders(g) };
                let mut best: Option<(i32, Vec<usize>, Cell)> = None;
                for by in self.ideas(g, bad > 0) {
                    for set in [&with, &alone] {
                        if let Some((worse, before)) = self.go(set, by, hope) {
                            self.undo(before);
                            if worse <= -WORTH && best.as_ref().is_none_or(|b| worse < b.0) {
                                best = Some((worse, set.clone(), by));
                            }
                        }
                        if with.len() == 1 {
                            break;
                        }
                    }
                }
                if let Some((_, set, by)) = best {
                    self.go(&set, by, i32::MAX);
                    // Those around it may have better places now.
                    for j in self.joints_of(&set) {
                        for (o, _) in &self.ends[j] {
                            quiet[*o as usize] = false;
                        }
                    }
                    moved = true;
                } else {
                    quiet[g] = true;
                }
            }
            if !moved {
                break;
            }
        }
        self.improve_wires();
    }

    fn improve_wires(&mut self) {
        for j in 0..self.trees.len() {
            let targets = self.targets(j);
            if self.model.joints[j].frozen || targets.len() < 2 || targets.len() > MANY {
                continue;
            }
            let old = std::mem::take(&mut self.trees[j]);
            self.grid.lift_tree(&old, j);
            let cost = self.grid.cost(&old, &targets, j);
            // People draw wires in patterns, so they keep their way unless something is wrong
            // with it, or it is far from the best.
            let mut fresh = None;
            if cost.trouble() >= WORTH_WIRE {
                let mut tree = Tree::default();
                let done = self.grid.connect(&mut tree, &targets, j);
                fresh = done.map(|()| tree).filter(|t| {
                    let new = self.grid.cost(t, &targets, j);
                    let mends = new.faults + WORTH_WIRE <= cost.faults
                        && new.all() + WORTH_WIRE <= cost.all();
                    mends
                        || new.all() * 2 <= cost.all()
                            && new.trouble() + 2 * WORTH_WIRE <= cost.trouble()
                });
            }
            self.changed[j] |= fresh.is_some();
            let tree = fresh.unwrap_or(old);
            self.grid.put_tree(&tree, j);
            self.trees[j] = tree;
        }
    }

    // ---- for texts -------------------------------------------------------------------------

    /// What a text would cost somewhere, beside the texts and parts in `own`.
    pub fn text_cost(&self, group: usize, room: usize, area: Rect) -> i32 {
        let own = self.model.groups[group].rooms[room];
        let mut sum = self.grid.wires_in(own.what, area, &[]);
        for (o, other) in self.model.groups.iter().enumerate() {
            if !self.areas[o].touches(&area) {
                continue;
            }
            for (k, r) in other.rooms.iter().enumerate() {
                if (o, k) == (group, room) || !overlap(&area, &r.area, 0) {
                    continue;
                }
                // Some have their value inside of the body.
                if r.owner == own.owner && r.what == What::Body && inside(&r.area, &area) {
                    continue;
                }
                if !overlap(&area, &r.area, MM / 5) {
                    sum += 5;
                } else {
                    sum += match r.what {
                        What::Pin => 2 * price_of(What::Pin),
                        w => 3 * price_of(w).min(30),
                    };
                }
            }
        }
        if !self.model.paper.grown(-MARGIN).contains(area.min)
            || !self.model.paper.grown(-MARGIN).contains(area.max)
        {
            sum += 100;
        }
        for f in &self.model.frames {
            // Half in and half out of a frame.
            let (a, b) = (f.contains(area.min), f.contains(area.max));
            if f.touches(&area) && !(a && b) && !(area.min.x < f.min.x && area.max.x > f.max.x) {
                sum += 20;
            }
        }
        sum
    }

    pub fn put_text(&mut self, group: usize, room: usize, area: Rect) {
        let r = self.model.groups[group].rooms[room];
        self.grid.put_room(r.what, r.area, -1);
        self.grid.put_room(r.what, area, 1);
        self.model.groups[group].rooms[room].area = area;
        self.areas[group] = self.model.groups[group].area();
    }
}

/// How much two groups lie on each other.
fn clash(a: &Group, b: &Group) -> i32 {
    let mut sum = 0;
    for r in &a.rooms {
        for o in &b.rooms {
            if !overlap(&r.area, &o.area, MM / 4) {
                let bodies = r.what == What::Body && o.what == What::Body;
                if bodies && overlap(&r.area, &o.area, -MM) {
                    sum += CLOSE;
                }
                continue;
            }
            // A symbol can be the frame around others.
            let (small, large) = if size(&r.area) < size(&o.area) { (r, o) } else { (o, r) };
            if large.what == What::Body
                && size(&large.area) > 100.0 * size(&small.area)
                && inside(&large.area, &small.area)
            {
                continue;
            }
            sum += match (r.what, o.what) {
                (What::Body, What::Body) => 150,
                (What::Pin, What::Pin) => 20,
                (What::Body, _) | (_, What::Body) => 60,
                _ => 40,
            };
        }
    }
    sum
}

fn inside(a: &Rect, b: &Rect) -> bool {
    a.contains(b.min) && a.contains(b.max)
}

fn size(r: &Rect) -> f64 {
    let (w, h) = r.size();
    w as f64 * h as f64
}
