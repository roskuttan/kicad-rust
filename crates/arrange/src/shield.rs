//! Metal shields over a part of the board. They are soldered on as a frame, and what is weak or fast
//! goes under them. Libraries draw only the frame, so nothing else tells that a shield is not a large
//! part, and that the board is not to be made larger for it.

use crate::problem::{POSES, Part, Place, Shape, shifted, turned};
use ecad_board::{Board, Footprint, Layer, PadKind};
use ecad_geom::{Angle, MM, Nm, Rect, pt};
use ecad_roles::{Kind, NetKind, Roles};
use ecad_shape::closed::courtyard;

/// A part that belongs under a shield.
#[derive(Clone, Debug)]
pub struct Cover {
    /// The shield and the part.
    pub parts: [u32; 2],
    /// The room under the shield, for each way that it can lie.
    room: [Rect; POSES],
}

/// What a millimetre costs that a part sticks out from under its shield, in millimetres of track.
const OUT: f64 = 3.0;
/// Shields narrower than this inside, in millimetres, are something else.
const NARROW: Nm = 5 * MM;
/// Parts and their tracks fill at most so much of the room under a shield.
const FILLED: f64 = 0.55;

impl Cover {
    /// What it costs with the shield and the part at these places.
    pub fn cost(&self, part: &Part, shield: Place, place: Place) -> f64 {
        let room = shifted(&self.room[usize::from(shield.pose)], shield.at);
        let own = shifted(&part.shapes[usize::from(place.pose)].extent, place.at);
        let out = |lies: Nm| f64::from(lies.max(0)) / f64::from(MM);
        let x = out(room.min.x - own.min.x).max(out(own.max.x - room.max.x));
        let y = out(room.min.y - own.min.y).max(out(own.max.y - room.max.y));
        OUT * (x + y)
    }
}

/// The room inside a frame of pads, as the largest box around the middle that no pad reaches into.
fn room_in(f: &Footprint, base: Angle, shape: &Shape) -> Option<Rect> {
    let all = shape.copper;
    let middle = crate::state::middle(&all);
    let mut room = all;
    for p in &shape.pins {
        let (min, max) = (p.at - pt(p.half.0, p.half.1), p.at + pt(p.half.0, p.half.1));
        // Which side of the frame it is part of: the one that it is nearest to.
        let far = [p.at.x - all.min.x, all.max.x - p.at.x, p.at.y - all.min.y, all.max.y - p.at.y];
        match (0..4).min_by_key(|&i| far[i])? {
            0 => room.min.x = room.min.x.max(max.x),
            1 => room.max.x = room.max.x.min(min.x),
            2 => room.min.y = room.min.y.max(max.y),
            _ => room.max.y = room.max.y.min(min.y),
        }
    }
    // The courtyard of a frame has a hole, a little smaller than the room between the pads.
    for p in &courtyard(f, if f.side == Layer::B_CU { Layer::B_COURTYARD } else { Layer::F_COURTYARD }).area.polygons {
        for hole in &p.holes {
            let hole = Rect::of(hole.iter().map(|&p| f.transform.invert(p).rotated(base)));
            if hole.contains(middle) {
                room = common(&room, &hole);
            }
        }
    }
    let is_around = room.min.x < middle.x && room.max.x > middle.x && room.min.y < middle.y && room.max.y > middle.y;
    (is_around && room.size().0.min(room.size().1) > i64::from(NARROW)).then_some(room)
}

/// Makes frames of the shields among the parts, and finds what goes under them. What is
/// under a shield takes no room of its own on the board.
pub fn covers(board: &Board, roles: &Roles, parts: &mut [Part]) -> Vec<Cover> {
    let mut out = Vec::new();
    let mut taken = vec![false; parts.len()];
    for s in (0..parts.len()).filter(|&i| parts[i].kind == Kind::Shield).collect::<Vec<_>>() {
        let Some(room) = room_in(&board.footprints[s], parts[s].base, &parts[s].shapes[0]) else { continue };
        let side = parts[s].stands_on();
        let room: [Rect; POSES] = std::array::from_fn(|pose| {
            let own = if pose < 4 { room } else { crate::problem::mirrored(room) };
            turned(own, pose % 4)
        });
        for (pose, r) in room.iter().enumerate() {
            let on = if pose < 4 { side } else { 1 - side };
            let shape = &mut parts[s].shapes[pose];
            shape.boxes[on] = shape.boxes[on].iter().flat_map(|b| around(b, r)).collect();
        }
        let size = |r: &Rect| r.size().0 as f64 * r.size().1 as f64 / f64::from(MM).powi(2);
        let (mut left, all) = (FILLED * size(&room[0]), size(&room[0]));
        for i in under(board, roles, parts, s) {
            let own = &parts[i].shapes[0].extent;
            let fits = own.size().0.max(own.size().1) < room[0].size().0.min(room[0].size().1);
            if taken[i] || parts[i].stands_on() != side || !fits || size(own) > left {
                continue;
            }
            left -= size(own);
            taken[i] = true;
            out.push(Cover { parts: [s as u32, i as u32], room });
        }
        let filled = FILLED * all - left;
        parts[s].area -= filled.min(parts[s].area);
    }
    out
}

fn common(a: &Rect, b: &Rect) -> Rect {
    Rect {
        min: pt(a.min.x.max(b.min.x), a.min.y.max(b.min.y)),
        max: pt(a.max.x.min(b.max.x), a.max.y.min(b.max.y)),
    }
}

/// What is left of a box without the room in it.
fn around(b: &Rect, room: &Rect) -> Vec<Rect> {
    let r = common(b, room);
    if r.min.x >= r.max.x || r.min.y >= r.max.y {
        return vec![*b];
    }
    let four = [
        Rect { max: pt(r.min.x, b.max.y), ..*b },
        Rect { min: pt(r.max.x, b.min.y), ..*b },
        Rect { min: pt(r.min.x, b.min.y), max: pt(r.max.x, r.min.y) },
        Rect { min: pt(r.min.x, r.max.y), max: pt(r.max.x, b.max.y) },
    ];
    four.into_iter().filter(|r| r.min.x < r.max.x && r.min.y < r.max.y).collect()
}

/// The parts that may go under a shield, those first that need it the most: chips that a cable or an
/// antenna for radio leads to, and what is around them. If the shield is drawn on a page with chips of
/// its own, it is only for that page.
fn under(board: &Board, roles: &Roles, parts: &[Part], shield: usize) -> Vec<usize> {
    let may = |i: usize| {
        let f = &board.footprints[i];
        let is_flat = f.pads.iter().all(|p| p.kind != PadKind::ThroughHole);
        let is_out = matches!(parts[i].kind, Kind::Connector | Kind::Switch | Kind::Battery | Kind::Led | Kind::TestPoint | Kind::Shield | Kind::Relay);
        is_flat && !is_out && !parts[i].is_fixed && parts[i].ride.is_none() && !parts[i].pads.is_empty()
    };
    let page = |i: usize| crate::unit::sheet(board, &board.footprints[i]);
    let own = page(shield);
    let mut all: Vec<usize> = (0..parts.len()).filter(|&i| may(i)).collect();
    if all.iter().any(|&i| parts[i].kind.is_chip() && page(i) == own) {
        all.retain(|&i| page(i) == own);
    }
    // How many nets away from a radio connector each part is, along signals only.
    let is_radio = |i: usize| {
        let name = board.footprints[i].lib_id.to_uppercase();
        ["SMA", "COAX", "U.FL", "UFL", "MMCX", "MCX", "BNC", "ANTENNA"].iter().any(|w| name.contains(w))
    };
    let nets = |i: usize| board.footprints[i].pads.iter().map(|p| p.net.0 as usize);
    let is_signal = |n: usize| roles.nets.get(n).is_some_and(|n| n.kind == NetKind::Signal);
    let mut far = vec![usize::MAX; parts.len()];
    let mut now: Vec<usize> = (0..parts.len()).filter(|&i| is_radio(i)).collect();
    let mut seen = vec![false; board.nets.len()];
    now.iter().for_each(|&i| far[i] = 0);
    for step in 1.. {
        let new: Vec<usize> = now.iter().flat_map(|&i| nets(i)).filter(|&n| is_signal(n) && !std::mem::replace(&mut seen[n], true)).collect();
        now = (0..parts.len()).filter(|&i| far[i] == usize::MAX && nets(i).any(|n| new.contains(&n))).collect();
        if now.is_empty() {
            break;
        }
        now.iter().for_each(|&i| far[i] = step);
    }
    // Parts that hang on supplies only follow what they belong to.
    for b in &roles.bonds {
        let [a, b] = [b.from.part as usize, b.to.part as usize];
        far[a] = far[a].min(far[b].saturating_add(1));
    }
    all.sort_by_key(|&i| far[i]);
    all
}
