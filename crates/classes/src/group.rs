//! Signals that have to be equally long, because a memory looks at them at the same moment.

use ecad_board::NetId;
use ecad_intent::{Duty, Intent, Memory, MemoryKind};
use ecad_roles::{Kind, Roles};
use std::collections::BTreeMap;

/// Lines that have to be equally long.
#[derive(Clone, PartialEq, Debug)]
pub struct Group {
    /// Of the net class that marks them, such as `DDR4 U2 byte 0`.
    pub name: String,
    pub nets: Vec<NetId>,
    /// How much earlier than the last one a signal may come, in picoseconds.
    pub most: f64,
    /// The parts between which it counts, the sender first. Empty if it is about the whole nets.
    pub ways: Vec<(String, String)>,
    pub why: String,
}

/// How far apart the lines of a byte may be, and the commands and their clock, in picoseconds.
///
/// Up to DDR4 they are what chip makers ask for:
/// - DDR4: TI 2 and 3 (SPRAD06C); NXP allows 20 mils (3.4 ps) and 10 mils (AN5097).
/// - DDR3 and older: about a twentieth and a tenth of the time of one bit.
///
/// Newer memories learn when to look at each line, so makers allow far more: AMD 50 for DDR5 and
/// LPDDR5 (UG863), TI 150 for LPDDR4. A fifth of what the strictest one allows leaves the rest to
/// the packages of the chips, whose lengths nobody tells us.
fn limits(kind: MemoryKind) -> (f64, f64) {
    match kind {
        MemoryKind::Sdram => (150.0, 150.0),
        MemoryKind::Octal => (50.0, 50.0),
        MemoryKind::Unknown | MemoryKind::Ddr1 => (50.0, 100.0),
        MemoryKind::Ddr2 => (20.0, 40.0),
        MemoryKind::Ddr3 | MemoryKind::Lpddr3 => (10.0, 20.0),
        MemoryKind::Ddr4 => (2.0, 3.0),
        MemoryKind::Lpddr4 | MemoryKind::Ddr5 | MemoryKind::Lpddr5 => (10.0, 10.0),
    }
}

pub(crate) fn groups(intent: &Intent, roles: &Roles, is_free: &dyn Fn(NetId) -> bool) -> Vec<Group> {
    let mut out = Vec::new();
    let name = |m: &Memory| roles.parts[m.part as usize].reference.as_str();
    for m in &intent.memories {
        let kind = m.kind.name();
        if !m.pins.iter().any(|p| p.duty == Duty::Strobe) {
            // Everything is read with the clock, once in each turn.
            let nets = distinct(m.pins.iter().filter(|p| p.duty != Duty::Slow).map(|p| p.net));
            out.push(Group {
                name: format!("{kind} {} lines", name(m)),
                nets,
                most: limits(m.kind).0,
                ways: Vec::new(),
                why: format!("{} reads and sends all of them with its clock", name(m)),
            });
            continue;
        }
        for lane in m.lanes() {
            let is_data = m.of_lane(lane).any(|p| p.duty == Duty::Data);
            let nets = distinct(m.of_lane(lane).map(|p| p.net));
            if !is_data || nets.len() < 3 {
                continue;
            }
            out.push(Group {
                name: format!("{kind} {} {lane}", name(m)),
                nets,
                most: limits(m.kind).0,
                ways: Vec::new(),
                why: format!("{} reads these lines at the moment that their strobe tells", name(m)),
            });
        }
    }
    // Chips that share a clock get the same commands, one after the other.
    let mut shared: BTreeMap<Vec<NetId>, Vec<(&Memory, Option<char>)>> = BTreeMap::new();
    for m in intent.memories.iter().filter(|m| m.pins.iter().any(|p| p.duty == Duty::Strobe)) {
        for channel in m.channels() {
            let clocks = distinct(m.commands(channel).filter(|p| p.duty == Duty::Clock).map(|p| p.net));
            // Without its clock, a channel is not in use.
            if !clocks.is_empty() {
                shared.entry(clocks).or_default().push((m, channel));
            }
        }
    }
    // One clock can be for the two channels of a module.
    let several = shared.values().map(|s| s.len()).sum::<usize>() > intent.memories.len() || shared.len() > 1;
    for (_, all) in shared {
        let mut by_channel: BTreeMap<Option<char>, Vec<&Memory>> = BTreeMap::new();
        all.iter().for_each(|(m, c)| by_channel.entry(*c).or_default().push(m));
        for (channel, memories) in by_channel {
            let nets = distinct(memories.iter().flat_map(|m| m.commands(channel)).map(|p| p.net));
            if nets.len() < 4 {
                continue;
            }
            let kind = memories[0].kind;
            let chips: Vec<&str> = memories.iter().map(|m| name(m)).collect();
            let from = controller(intent, roles, &nets);
            let whose = if several { format!(" {}", chips.join(" ")) } else { String::new() };
            let of = channel.map(|c| format!(" of channel {c}")).unwrap_or_default();
            let way = |to: &&str| Some((from.clone()?, (*to).to_owned()));
            out.push(Group {
                name: format!("{}{whose} commands{of}", kind.name()),
                nets,
                most: limits(kind).1,
                ways: chips.iter().filter_map(way).collect(),
                why: format!("{} read{} them with the clock", chips.join(" and "), if chips.len() > 1 { "" } else { "s" }),
            });
        }
    }
    out.retain(|g| g.nets.iter().all(|&n| is_free(n)));
    out
}

fn distinct(nets: impl Iterator<Item = NetId>) -> Vec<NetId> {
    let mut nets: Vec<NetId> = nets.collect();
    nets.sort_unstable();
    nets.dedup();
    nets
}

/// The chip or the plug that most of these nets come from.
fn controller(intent: &Intent, roles: &Roles, nets: &[NetId]) -> Option<String> {
    let mut count: BTreeMap<u32, usize> = BTreeMap::new();
    for &net in nets {
        let mut parts: Vec<u32> = roles.nets[net.0 as usize].pads.iter().map(|p| p.part).collect();
        parts.sort_unstable();
        parts.dedup();
        parts.into_iter().for_each(|p| *count.entry(p).or_default() += 1);
    }
    let is_memory = |p: u32| intent.memories.iter().any(|m| m.part == p);
    let is_one = |p: u32| matches!(roles.parts[p as usize].kind, Kind::Chip | Kind::Connector) && !is_memory(p);
    let found = count.into_iter().filter(|&(p, n)| is_one(p) && 2 * n > nets.len()).max_by_key(|&(p, n)| (n, p))?;
    Some(roles.parts[found.0 as usize].reference.clone())
}
