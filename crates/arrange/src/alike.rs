//! Circuits that repeat, such as the channels of a mixer, are laid out alike, and knobs, switches
//! and connectors of one kind stand in rows. The wires alone would scatter them.

use crate::circuits::repeated;
use crate::moves::{on_grid, turned};
use crate::problem::{Part, Place};
use crate::random::Random;
use ecad_board::Board;
use ecad_geom::{Angle, Nm, Pt, Rect, pt};
use ecad_roles::{Kind, Roles};
use std::collections::BTreeMap;

/// Where a part goes when the same part of another channel moves by `by` to a pose. Its own channel is
/// turned against that one by some quarters.
pub fn along(old: Place, by: Pt, pose: u8, quarters: u8) -> Place {
    let by = by.rotated(Angle(90.0 * f64::from(quarters)));
    Place { at: old.at + by, pose: (pose & 4) | ((pose + quarters) & 3) }
}

/// The same circuit several times, from a sheet that the schematic uses more than once, or found by
/// `circuits.rs`.
#[derive(Clone, Debug)]
pub struct Team {
    /// For each time, its parts. The same place in each list is the same part of the circuit.
    pub channels: Vec<Vec<u32>>,
}

#[derive(Clone, Copy, Debug)]
struct Mate {
    team: u32,
    channel: u32,
    slot: u32,
}

/// Parts that should be in line with each other.
#[derive(Clone, Debug)]
struct Row {
    parts: Vec<u32>,
    weight: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Alike {
    pub teams: Vec<Team>,
    mates: Vec<Option<Mate>>,
    rows: Vec<Row>,
    /// For each part, the rows that it is in.
    rows_of: Vec<Vec<u32>>,
}

/// Knobs, switches and connectors, which people see and use.
fn is_for_hands(p: &Part) -> bool {
    let letters = p.reference.trim_end_matches(|c: char| !c.is_ascii_alphabetic());
    let is_knob = matches!(letters, "RV" | "POT" | "VR") && p.pads.len() >= 3;
    is_knob || matches!(p.kind, Kind::Connector | Kind::Switch)
}

/// The way from the first page to the symbol of each part, as ids of sheets.
fn paths(board: &Board) -> Vec<Vec<&str>> {
    let path = |f: &ecad_board::Footprint| {
        let node = board.doc.find(f.node, "path")?;
        let text = board.doc.raw(board.doc.arg(node, 0)?).trim_matches('"');
        Some(text.split('/').filter(|s| !s.is_empty()).collect())
    };
    board.footprints.iter().map(|f| path(f).unwrap_or_default()).collect()
}

fn teams(board: &Board, parts: &[Part]) -> Vec<Team> {
    let paths = paths(board);
    let mut same_symbol: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, path) in paths.iter().enumerate().filter(|(i, p)| p.len() > 1 && !parts[*i].is_fixed && parts[*i].is_free()) {
        same_symbol.entry(path[path.len() - 1]).or_default().push(i);
    }
    // For each part of a circuit: where it is but for the sheet that repeats, and its copies.
    type Slot<'a> = (usize, Vec<&'a str>);
    let mut slots: BTreeMap<Slot, Vec<(&str, u32)>> = BTreeMap::new();
    for all in same_symbol.values().filter(|a| a.len() > 1) {
        let first = &paths[all[0]];
        let differs = |k: &usize| all.iter().any(|&i| paths[i].get(*k) != first.get(*k));
        let Some(k) = (0..first.len() - 1).find(differs) else { continue };
        for &i in all.iter().filter(|&&i| paths[i].len() > k + 1) {
            let mut rest = paths[i].clone();
            let channel = rest.remove(k);
            slots.entry((k, rest)).or_default().push((channel, i as u32));
        }
    }
    let mut teams: BTreeMap<Vec<&str>, Vec<Vec<u32>>> = BTreeMap::new();
    for mut copies in slots.into_values() {
        copies.sort_unstable();
        let one = |c: &(&str, u32)| {
            let (f, p) = (&board.footprints[c.1 as usize], &parts[c.1 as usize]);
            (&f.lib_id, p.stands_on(), p.pads.len())
        };
        let is_same = copies.windows(2).all(|c| c[0].0 != c[1].0 && one(&c[0]) == one(&c[1]));
        if is_same && copies.len() > 1 {
            let (channels, parts): (Vec<&str>, Vec<u32>) = copies.into_iter().unzip();
            teams.entry(channels).or_default().push(parts);
        }
    }
    let team = |slots: Vec<Vec<u32>>| Team {
        channels: (0..slots[0].len()).map(|c| slots.iter().map(|s| s[c]).collect()).collect(),
    };
    teams.into_values().filter(|slots| slots.len() > 1).map(team).collect()
}

impl Alike {
    pub fn new(board: &Board, roles: &Roles, parts: &[Part]) -> Alike {
        let mut teams = teams(board, parts);
        let mut is_taken = vec![false; parts.len()];
        teams.iter().flat_map(|t| t.channels.iter().flatten()).for_each(|&p| is_taken[p as usize] = true);
        teams.extend(repeated(board, roles, parts, is_taken));
        let mut mates = vec![None; parts.len()];
        for (t, team) in teams.iter().enumerate() {
            for (c, channel) in team.channels.iter().enumerate() {
                for (k, &i) in channel.iter().enumerate() {
                    mates[i as usize] = Some(Mate { team: t as u32, channel: c as u32, slot: k as u32 });
                }
            }
        }
        // The channels themselves, each one by its first part.
        let mut rows: Vec<Row> = teams.iter().map(|t| Row {
            parts: t.channels.iter().map(|c| c[0]).collect(),
            weight: 1.0 + 0.15 * t.channels[0].len() as f64,
        }).collect();
        let mut hands: BTreeMap<(&str, Option<u32>), Vec<u32>> = BTreeMap::new();
        for (i, _) in parts.iter().enumerate().filter(|(_, p)| is_for_hands(p) && p.wish.is_none()) {
            let mate: Option<Mate> = mates[i];
            // The other channels look the same.
            if mate.is_none_or(|m| m.channel == 0) {
                let key = (board.footprints[i].lib_id.as_str(), mate.map(|m| m.team));
                hands.entry(key).or_default().push(i as u32);
            }
        }
        for ((_, team), of) in hands {
            if of.len() > 2 && of.iter().any(|&i| !parts[i as usize].is_fixed) {
                let count = team.map_or(1, |t| teams[t as usize].channels.len());
                rows.push(Row { parts: of, weight: 5.0 * count as f64 });
            }
        }
        let mut rows_of = vec![Vec::new(); parts.len()];
        for (r, row) in rows.iter().enumerate() {
            row.parts.iter().for_each(|&i| rows_of[i as usize].push(r as u32));
        }
        Alike { teams, mates, rows, rows_of }
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn rows_of(&self, part: usize) -> &[u32] {
        &self.rows_of[part]
    }

    /// What it costs that parts are not in line or not evenly apart, in millimetres of track.
    pub fn row_cost(&self, row: usize, places: &[Place]) -> f64 {
        let row = &self.rows[row];
        let place = |k: usize| places[row.parts[k] as usize];
        // How far two are from being in line, and how far apart they are.
        let between = |a: Place, b: Place| {
            let by = b.at - a.at;
            let (x, y) = (by.x.abs(), by.y.abs());
            let turned = if a.pose == b.pose { 0 } else { 3_000_000 };
            (x.min(y).saturating_add(turned), x.max(y), x < y)
        };
        // The shortest tree that holds them all together, so that they do not only stand in pairs.
        let mut rest: Vec<(usize, (Nm, Nm, bool))> =
            (1..row.parts.len()).map(|k| (k, between(place(0), place(k)))).collect();
        let mut sum = 0.0;
        let mut gaps: [Vec<Nm>; 2] = Default::default();
        // Steep near the line, and flat where a part has to go somewhere else anyway.
        let cost = |off: Nm| (1.0 + f64::from(off) / 0.5e6).ln() * 1.5;
        while let Some(next) = (0..rest.len()).min_by_key(|&r| rest[r].1) {
            let (k, (off, gap, is_down)) = rest.swap_remove(next);
            sum += cost(off);
            gaps[usize::from(is_down)].push(gap);
            for r in &mut rest {
                r.1 = r.1.min(between(place(k), place(r.0)));
            }
        }
        for gaps in &mut gaps {
            gaps.sort_unstable();
            for k in 0..if gaps.len() > 1 { gaps.len() } else { 0 } {
                let below = if k > 0 { gaps[k] - gaps[k - 1] } else { Nm::MAX };
                let above = gaps.get(k + 1).map_or(Nm::MAX, |g| g - gaps[k]);
                sum += 0.4 * cost(below.min(above));
            }
        }
        sum * row.weight
    }

    /// Whether a part moves by itself, or for all that move with it.
    pub fn leads(&self, part: usize) -> bool {
        self.mates[part].is_none_or(|m| m.channel == 0)
    }

    /// The same part in the other channels, and how many quarters each of those is turned against
    /// the channel of this one.
    pub fn mates<'a>(&'a self, part: usize, places: &'a [Place]) -> impl Iterator<Item = (u32, u8)> + 'a {
        let all = self.mates[part].map(|m| (m, &self.teams[m.team as usize].channels));
        all.into_iter().flat_map(move |(m, channels)| {
            // A channel looks the way its first part does.
            let pose = |c: usize| places[channels[c][0] as usize].pose & 3;
            let own = pose(m.channel as usize);
            let others = channels.iter().enumerate().filter(move |(c, _)| *c != m.channel as usize);
            others.map(move |(c, parts)| (parts[m.slot as usize], (pose(c) + 4 - own) & 3))
        })
    }

    /// Makes the other channels follow a change. Takes the change back if one would leave the board.
    pub fn follow(&self, places: &[Place], bounds: &Rect, change: &mut Vec<(u32, Place)>) {
        if self.teams.is_empty() {
            return;
        }
        let mut done: Vec<(u32, u32)> = Vec::new();
        let own = std::mem::take(change);
        for (i, new) in own {
            let Some(m) = self.mates[i as usize] else {
                change.push((i, new));
                continue;
            };
            // Of two copies in one change, the first one leads.
            if done.contains(&(m.team, m.slot)) {
                continue;
            }
            done.push((m.team, m.slot));
            change.push((i, new));
            let by = new.at - places[i as usize].at;
            change.extend(self.mates(i as usize, places).map(|(j, q)| (j, along(places[j as usize], by, new.pose, q))));
        }
        if !done.is_empty() && !change.iter().all(|c| bounds.contains(c.1.at)) {
            change.clear();
        }
    }

    /// Moves whole channels: shifts one, exchanges two, puts them in line or evenly apart, or turns
    /// them all.
    pub fn move_channels(&self, places: &[Place], bounds: &Rect, random: &mut Random, window: f64, out: &mut Vec<(u32, Place)>) {
        out.clear();
        let team = &self.teams[random.below(self.teams.len())];
        let count = team.channels.len();
        let at = |c: usize| places[team.channels[c][0] as usize].at;
        let own = random.below(count);
        let other = (own + 1 + random.below(count - 1)) % count;
        let mut shift = |c: usize, by: Pt| {
            out.extend(team.channels[c].iter().map(|&i| {
                let old = places[i as usize];
                (i, Place { at: old.at + by, ..old })
            }));
        };
        let apart = at(other) - at(own);
        match random.below(11) {
            0 => {
                // To the other side of the board, turned around.
                let about = on_grid(pt(bounds.min.x / 2 + bounds.max.x / 2, bounds.min.y / 2 + bounds.max.y / 2));
                out.extend(team.channels[own].iter().map(|&i| (i, turned(places[i as usize], about, 2))));
            }
            1..=3 => {
                let by = pt(random.around(window) as Nm, random.around(window) as Nm);
                shift(own, on_grid([by, pt(by.x, 0), pt(0, by.y)][random.below(3)]));
            }
            4 | 5 => {
                shift(own, apart);
                shift(other, pt(-apart.x, -apart.y));
            }
            6 | 7 => shift(own, if apart.x.abs() < apart.y.abs() { pt(apart.x, 0) } else { pt(0, apart.y) }),
            8 | 9 if count > 2 => {
                // As far beyond one as that one is from the next, or in the middle between them.
                let third = (0..count).filter(|&c| c != own && c != other).nth(random.below(count - 2)).unwrap_or(other);
                let (a, b) = (at(other), at(third));
                let middle = pt(a.x / 2 + b.x / 2, a.y / 2 + b.y / 2);
                let to = if random.below(2) == 0 { a + (a - b) } else { on_grid(middle) };
                shift(own, to - at(own));
            }
            _ => {
                let quarters = 1 + random.below(3) as u8;
                // All of them, or one alone, such as the sockets at the other edge of a board.
                let all = if random.below(2) == 0 { 0..count } else { own..own + 1 };
                for channel in &team.channels[all] {
                    // Around the middle of its parts.
                    let sum = channel.iter().fold((0i64, 0i64), |s, &i| {
                        let p = places[i as usize].at;
                        (s.0 + i64::from(p.x), s.1 + i64::from(p.y))
                    });
                    let first = places[channel[0] as usize].at;
                    let n = channel.len() as i64;
                    // Rounded from the first part on, so that all channels turn alike.
                    let from = (sum.0 - n * i64::from(first.x), sum.1 - n * i64::from(first.y));
                    let about = first + on_grid(pt((from.0 / n) as Nm, (from.1 / n) as Nm));
                    out.extend(channel.iter().map(|&i| (i, turned(places[i as usize], about, quarters))));
                }
            }
        }
        if !out.iter().all(|c| bounds.contains(c.1.at)) {
            out.clear();
        }
    }

    /// Puts the channels at random places, each one in its own part of the board.
    pub fn scatter(&self, bounds: &Rect, random: &mut Random, places: &mut [Place]) {
        let (w, h) = bounds.size();
        for team in &self.teams {
            let count = team.channels.len();
            let columns = ((count as f64 * w as f64 / h.max(1) as f64).sqrt().ceil() as usize).clamp(1, count);
            let rows = count.div_ceil(columns);
            let cell = (w as Nm / columns as Nm, h as Nm / rows as Nm);
            let mut cells: Vec<usize> = (0..columns * rows).collect();
            for k in 0..count {
                let other = k + random.below(cells.len() - k);
                cells.swap(k, other);
            }
            for slot in 0..team.channels[0].len() {
                let by = pt((random.part() * f64::from(cell.0)) as Nm, (random.part() * f64::from(cell.1)) as Nm);
                let pose = random.below(4) as u8;
                for (channel, &c) in team.channels.iter().zip(&cells) {
                    let corner = pt(cell.0 * (c % columns) as Nm, cell.1 * (c / columns) as Nm);
                    let own = &mut places[channel[slot] as usize];
                    *own = Place { at: bounds.min + on_grid(corner) + on_grid(by), pose: (own.pose & 4) | pose };
                }
            }
        }
    }
}
