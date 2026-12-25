//! Finds places beside symbols for their fields, where nothing else is.

use crate::model::level;
use crate::picture::{What, overlap};
use crate::state::State;
use ecad_geom::{HAlign, MM, Nm, Pt, Rect, pt};
use ecad_schematic::{Design, Turn};
use ecad_sexpr::NodeId;
use std::collections::HashMap;

/// Where a field goes, as [`ecad_schematic::Edit::put_field`] takes it.
#[derive(Clone, Copy, Debug)]
pub struct Put {
    pub field: NodeId,
    /// Before its symbol moves.
    pub at: Pt,
    pub vertical: bool,
    pub align: HAlign,
}

/// Between a body and its fields.
const GAP: Nm = MM * 3 / 5;
/// Between two fields.
const LEADING: Nm = MM * 3 / 10;
const GRID: Nm = 635_000;
/// A new place has to be this much better.
const WORTH: i32 = 12;

struct Text {
    /// Index into the rooms of the group.
    room: usize,
    size: Pt,
    turn: Turn,
}

#[derive(Clone, Copy)]
struct Spot {
    area: Rect,
    align: HAlign,
}

/// Moves the fields that lie on something, or that something lies on.
pub fn place_texts(
    state: &mut State,
    design: &Design,
    sheet: usize,
    puts: &mut HashMap<NodeId, Put>,
) {
    let page = design.page(sheet);
    for s in &page.symbols {
        let Some(g) = state.model.groups.iter().position(|g| g.nodes.contains(&s.node)) else {
            continue;
        };
        let rooms = &state.model.groups[g].rooms;
        let mut texts: Vec<Text> = Vec::new();
        for f in s.fields.iter().filter(|f| !f.fixed) {
            let Some(room) = rooms.iter().position(|r| r.node == f.node) else { continue };
            let (w, h) = rooms[room].area.size();
            // Fields that a person or the program made level stay so. Upright ones are laid down.
            let upright = !puts.contains_key(&f.node) && f.vertical != (s.turn.y.0 != 0);
            let size = if upright { pt(h as Nm, w as Nm) } else { pt(w as Nm, h as Nm) };
            texts.push(Text { room, size, turn: s.turn });
        }
        if texts.is_empty() {
            continue;
        }
        let now: i32 = texts.iter().map(|t| state.text_cost(g, t.room, rooms[t.room].area)).sum();
        if now == 0 {
            continue;
        }
        let own = |what: What| {
            let all = rooms.iter().filter(|r| r.owner == s.node && r.what == what);
            all.fold(Rect::EMPTY, |all, r| all.union(r.area))
        };
        let mut body = own(What::Body);
        if body.is_empty() {
            body = own(What::Pin);
        }
        if body.is_empty() {
            continue;
        }

        let mut best: Option<(i32, Vec<Spot>)> = None;
        for (k, spots) in stacks(body, &texts).into_iter().enumerate() {
            let cost = cost_of(state, g, &texts, &spots) + k as i32 / 4;
            if best.as_ref().is_none_or(|b| cost < b.0) {
                best = Some((cost, spots));
            }
        }
        // If they do not fit together, each finds its own place.
        if best.as_ref().is_some_and(|b| b.0 >= 30) {
            let spots = apart(state, g, &texts, body);
            let cost = cost_of(state, g, &texts, &spots) + 6;
            if best.as_ref().is_none_or(|b| cost < b.0) {
                best = Some((cost, spots));
            }
        }
        let Some((_, spots)) = best.filter(|b| b.0 + WORTH <= now) else { continue };
        let by = state.model.groups[g].by;
        let snap = state.model.groups[g].snap;
        let back = pt(by.x * crate::model::STEP, by.y * crate::model::STEP) + snap;
        for (t, spot) in texts.iter().zip(spots) {
            let field = state.model.groups[g].rooms[t.room].node;
            state.put_text(g, t.room, spot.area);
            let (vertical, align) = level(t.turn, spot.align);
            let a = spot.area;
            let x = match spot.align {
                HAlign::Left => a.min.x,
                HAlign::Center => a.min.x + (a.max.x - a.min.x) / 2,
                HAlign::Right => a.max.x,
            };
            let at = pt(x, a.min.y + (a.max.y - a.min.y) / 2) - back;
            puts.insert(field, Put { field, at, vertical, align });
        }
    }
}

fn cost_of(state: &State, g: usize, texts: &[Text], spots: &[Spot]) -> i32 {
    let rooms = &state.model.groups[g].rooms;
    let mut sum = 0;
    for (i, (t, spot)) in texts.iter().zip(spots).enumerate() {
        sum += state.text_cost(g, t.room, spot.area);
        // Their old places count for nothing, but their new ones do.
        for (k, other) in texts.iter().enumerate().filter(|(k, _)| *k != i) {
            if overlap(&spot.area, &rooms[other.room].area, MM / 10) {
                sum -= 3 * crate::grid::ON_TEXT;
            }
            if k > i && overlap(&spot.area, &spots[k].area, MM / 10) {
                sum += 2 * 3 * crate::grid::ON_TEXT;
            }
        }
    }
    sum
}

fn on_grid(v: Nm) -> Nm {
    (v + GRID / 2).div_euclid(GRID) * GRID
}

fn spot(x: Nm, top: Nm, size: Pt, align: HAlign) -> Spot {
    let left = match align {
        HAlign::Left => x,
        HAlign::Center => x - size.x / 2,
        HAlign::Right => x - size.x,
    };
    Spot { area: Rect { min: pt(left, top), max: pt(left + size.x, top + size.y) }, align }
}

/// Places for all fields together, the usual ones first.
fn stacks(body: Rect, texts: &[Text]) -> Vec<Vec<Spot>> {
    let (w, h) = body.size();
    let middle = pt(body.min.x + (w / 2) as Nm, body.min.y + (h / 2) as Nm);
    let tall: Nm = texts.iter().map(|t| t.size.y + LEADING).sum::<Nm>() - LEADING;
    let stack = |x: Nm, top: Nm, align: HAlign| -> Vec<Spot> {
        let mut y = top;
        texts
            .iter()
            .map(|t| {
                let s = spot(x, y, t.size, align);
                y += t.size.y + LEADING;
                s
            })
            .collect()
    };
    let (left, right) =
        (on_grid(body.min.x - GAP - GRID / 2), on_grid(body.max.x + GAP + GRID / 2));
    let (above, below) = (body.min.y - GAP - tall, body.max.y + GAP);
    let mut out = Vec::new();
    let shifts = [0, 1, -1, 2, -2, 3, -3, 4, -4].map(|k| k * 2 * GRID);
    let beside = |out: &mut Vec<Vec<Spot>>, far: Nm| {
        for dy in shifts {
            out.push(stack(right + far, middle.y - tall / 2 + dy, HAlign::Left));
            out.push(stack(left - far, middle.y - tall / 2 + dy, HAlign::Right));
        }
    };
    let over = |out: &mut Vec<Vec<Spot>>, far: Nm| {
        for (x, align) in [
            (middle.x, HAlign::Center),
            (body.min.x, HAlign::Left),
            (body.max.x + GAP, HAlign::Left),
            (body.min.x - GAP, HAlign::Right),
        ] {
            out.push(stack(x, above - far, align));
            out.push(stack(x, below + far, align));
        }
        // The name above and the rest below.
        if let [first, rest @ ..] = texts
            && !rest.is_empty()
        {
            let mut all = vec![spot(
                middle.x,
                body.min.y - GAP - first.size.y - far,
                first.size,
                HAlign::Center,
            )];
            let mut y = below + far;
            for t in rest {
                all.push(spot(middle.x, y, t.size, HAlign::Center));
                y += t.size.y + LEADING;
            }
            out.push(all);
        }
    };
    // Beside upright parts, above and below lying ones and large ones.
    if h > w {
        beside(&mut out, 0);
        over(&mut out, 0);
    } else {
        over(&mut out, 0);
        beside(&mut out, 0);
    }
    for far in [2 * GRID, 4 * GRID] {
        beside(&mut out, far);
        over(&mut out, far);
    }
    out
}

/// A place for each field by itself.
fn apart(state: &State, g: usize, texts: &[Text], body: Rect) -> Vec<Spot> {
    let mut out: Vec<Spot> = Vec::new();
    for t in texts {
        let single = Text { room: t.room, size: t.size, turn: t.turn };
        let all = stacks(body, std::slice::from_ref(&single));
        let cost = |(k, s): (usize, &Vec<Spot>)| {
            let taken = out.iter().filter(|o| overlap(&o.area, &s[0].area, MM / 10)).count() as i32;
            state.text_cost(g, t.room, s[0].area) + taken * 80 + k as i32 / 4
        };
        let best = all.iter().enumerate().min_by_key(|(k, s)| (cost((*k, s)), *k));
        out.push(best.map_or(spot(body.max.x, body.min.y, t.size, HAlign::Left), |(_, s)| s[0]));
    }
    out
}
