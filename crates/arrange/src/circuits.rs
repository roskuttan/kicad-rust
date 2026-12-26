//! Finds circuits that repeat although the schematic draws each of them anew, such as the four ports
//! of a hub on one page. They are laid out alike, like sheets that are used several times.

use crate::alike::Team;
use crate::problem::Part;
use ecad_board::{Board, NetId};
use ecad_roles::{Kind, NetKind, PadRef, Roles};
use std::collections::{BTreeMap, BTreeSet};

/// Nets with more pads join whole parts of the board and say little about one circuit.
const FEW_PADS: usize = 6;
/// Copies count as the same circuit if they share this much of what the two most alike ones share.
const SHARED: f64 = 0.75;
/// A part with only one other is a circuit too if there are so many of them, such as a row of lights.
const MANY_COPIES: usize = 4;

/// How a part hangs on another one: by which pin and why, what it is, and by which pin of its own.
type Link<'a> = (&'a str, u8, &'a str, &'a str);

struct Finder<'a> {
    /// What each part is. Parts of the same look can stand for each other.
    look: Vec<Option<(&'a str, usize, usize)>>,
    /// The value and the reference, to pair those that hang on the same pins.
    order: Vec<(String, u32)>,
    links: Vec<Vec<(Link<'a>, u32)>>,
}

fn number(reference: &str) -> u32 {
    let start = reference.find(|c: char| c.is_ascii_digit()).unwrap_or(reference.len());
    reference[start..].chars().map_while(|c| c.to_digit(10)).fold(0, |n, d| n.saturating_mul(10).saturating_add(d))
}

impl<'a> Finder<'a> {
    fn new(board: &'a Board, roles: &'a Roles, parts: &[Part], is_taken: &[bool]) -> Finder<'a> {
        let is_carrier: BTreeSet<u32> = parts.iter().filter_map(|p| p.ride.map(|r| r.on)).collect();
        let look: Vec<_> = parts.iter().enumerate().map(|(i, p)| {
            let is_free = !p.is_fixed && p.is_free() && !is_taken[i] && p.ride.is_none() && !is_carrier.contains(&(i as u32));
            let is_circuit = p.kind != Kind::MountingHole && !p.pads.is_empty();
            (is_free && is_circuit).then(|| (board.footprints[i].lib_id.as_str(), p.stands_on(), p.pads.len()))
        }).collect();
        let order = roles.parts.iter().map(|p| {
            (p.value.map_or(String::new(), |v| format!("{v:e}")), number(&p.reference))
        }).collect();
        let mut links = vec![BTreeSet::new(); parts.len()];
        let mut join = |a: PadRef, b: PadRef, why: u8| {
            let Some((lib, ..)) = look[b.part as usize] else { return };
            if a.part != b.part {
                let link = (roles.pad(a).number.as_str(), why, lib, roles.pad(b).number.as_str());
                links[a.part as usize].insert((link, b.part));
            }
        };
        for (n, net) in roles.nets.iter().enumerate() {
            if roles.kind(NetId(n as u32)) == NetKind::Signal && n > 0 && net.pads.len() <= FEW_PADS {
                net.pads.iter().for_each(|&a| net.pads.iter().for_each(|&b| join(a, b, 0)));
            }
        }
        for bond in &roles.bonds {
            join(bond.from, bond.to, 1 + bond.kind as u8);
            join(bond.to, bond.from, 1 + bond.kind as u8);
        }
        Finder { look, order, links: links.into_iter().map(|l| l.into_iter().collect()).collect() }
    }

    /// Follows the wires of all copies at the same time, as far as they are the same.
    fn grow(&self, seeds: &[u32], is_taken: &[bool]) -> Vec<Vec<u32>> {
        let mut channels: Vec<Vec<u32>> = seeds.iter().map(|&s| vec![s]).collect();
        let mut used: BTreeSet<u32> = seeds.iter().copied().collect();
        let mut slot = 0;
        while slot < channels[0].len() {
            let mut next: Vec<BTreeMap<Link, Vec<u32>>> = Vec::new();
            let mut seen: BTreeMap<u32, usize> = BTreeMap::new();
            for (c, channel) in channels.iter().enumerate() {
                let mut by_link: BTreeMap<Link, Vec<u32>> = BTreeMap::new();
                for &(link, part) in &self.links[channel[slot] as usize] {
                    if used.contains(&part) || is_taken[part as usize] {
                        continue;
                    }
                    by_link.entry(link).or_default().push(part);
                    // What hangs on two copies belongs to none of them.
                    let first = seen.entry(part).or_insert(c);
                    if *first != c {
                        *first = usize::MAX;
                    }
                }
                next.push(by_link);
            }
            for link in next[0].keys() {
                let of_copy = |links: &BTreeMap<Link, Vec<u32>>| {
                    let mut all = links.get(link).cloned().unwrap_or_default();
                    all.retain(|p| !used.contains(p) && seen[p] != usize::MAX);
                    all.sort_by(|&a, &b| self.order[a as usize].cmp(&self.order[b as usize]));
                    all
                };
                let copies: Vec<Vec<u32>> = next.iter().map(of_copy).collect();
                let count = copies.iter().map(Vec::len).min().unwrap_or(0);
                for k in 0..count {
                    let is_same = copies.iter().all(|c| self.look[c[k] as usize] == self.look[copies[0][k] as usize]);
                    if is_same {
                        for (channel, copy) in channels.iter_mut().zip(&copies) {
                            channel.push(copy[k]);
                            used.insert(copy[k]);
                        }
                    }
                }
            }
            slot += 1;
        }
        channels
    }
}

/// Circuits that repeat, among the parts that are not taken yet.
pub(crate) fn repeated(board: &Board, roles: &Roles, parts: &[Part], mut is_taken: Vec<bool>) -> Vec<Team> {
    let finder = Finder::new(board, roles, parts, &is_taken);
    let mut kinds: BTreeMap<_, Vec<u32>> = BTreeMap::new();
    for (i, look) in finder.look.iter().enumerate() {
        // Resistors and capacitors are everywhere. A circuit has something else in it.
        let is_plain = matches!(roles.parts[i].kind, Kind::Resistor | Kind::Capacitor);
        if let Some(look) = look.filter(|_| !is_plain) {
            kinds.entry(look).or_default().push(i as u32);
        }
    }
    let mut kinds: Vec<Vec<u32>> = kinds.into_values().filter(|k| k.len() > 1).collect();
    kinds.sort_by_key(|k| std::cmp::Reverse(finder.look[k[0] as usize].map_or(0, |l| l.2)));
    let mut teams = Vec::new();
    for mut seeds in kinds {
        seeds.sort_by_key(|&s| finder.order[s as usize].1);
        while let Some(first) = (!seeds.is_empty()).then(|| seeds.remove(0)) {
            seeds.retain(|&s| !is_taken[s as usize]);
            if is_taken[first as usize] {
                continue;
            }
            let size = |s: u32| finder.grow(&[first, s], &is_taken)[0].len();
            let sizes: Vec<usize> = seeds.iter().map(|&s| size(s)).collect();
            let most = sizes.iter().copied().max().unwrap_or(0);
            let least = ((most as f64 * SHARED).ceil() as usize).max(2);
            // Fewer copies may share more. What counts is how many parts follow others.
            let levels: BTreeSet<usize> = sizes.iter().copied().filter(|&s| s >= least).collect();
            let of_level = |level: usize| {
                let near = seeds.iter().zip(&sizes).filter(|(_, s)| **s >= level).map(|(&s, _)| s);
                let group: Vec<u32> = std::iter::once(first).chain(near).collect();
                finder.grow(&group, &is_taken)
            };
            let worth = |c: &Vec<Vec<u32>>| (c.len() - 1) * (c[0].len() - 1);
            let Some(channels) = levels.into_iter().map(of_level).max_by_key(worth) else { continue };
            let few = if channels.len() >= MANY_COPIES { 2 } else { 3 };
            if channels[0].len() < few {
                continue;
            }
            channels.iter().flatten().for_each(|&p| is_taken[p as usize] = true);
            teams.push(Team { channels });
        }
    }
    teams
}
