//! Commands of memories that branch off instead of going from chip to chip.

use crate::Advisor;
use crate::mm;
use crate::route::{End, Web};
use crate::signal::DELAY;
use crate::text::{count, list, number};
use ecad_board::{NetId, Track};
use ecad_geom::Pt;
use ecad_guide::{Basis, Level, Mark, Tip};
use ecad_intent::{Bus, Chain, Memory, MemoryKind};
use ecad_roles::PadRef;
use std::collections::BTreeMap;

/// The longest side way to a chip to aim for, in millimetres. TI asks for less than 80 mils with DDR3
/// (SPRABI1D).
pub const SIDE_WAY: f64 = 2.0;
/// A side way is worth a word if a signal needs more than this part of an edge to its end. The example
/// `commands` of `ecad-channel` shows no harm up to 12 mm, a loss from 25 mm on, and shut eyes with DDR4 at
/// 50 mm.
const LATE: f64 = 0.5;

/// The longest side way of a line.
struct Branch {
    net: NetId,
    /// The part it leads to.
    to: u32,
    length: f64,
    /// From the pad to where the line goes on.
    way: Vec<Pt>,
}

/// Straight tracks in pieces, where others, vias or pads meet them in the middle.
fn in_pieces(tracks: &[Track], vias: &[Pt], pads: &[End]) -> Vec<Track> {
    let mut out = Vec::with_capacity(tracks.len());
    for t in tracks {
        if t.mid.is_some() || t.start == t.end {
            out.push(t.clone());
            continue;
        }
        let along = (t.end - t.start).vec();
        let whole = along.length();
        let half = f64::from(t.width) / 2.0;
        let ends = tracks.iter().filter(|o| o.layer == t.layer && o.node != t.node).flat_map(|o| [o.start, o.end]).map(|p| (p, half));
        let on = pads.iter().filter(|e| e.layers.contains(t.layer)).map(|e| (e.at, half.max(f64::from(e.reach))));
        let mut cuts: Vec<(f64, Pt)> = Vec::new();
        for (p, reach) in ends.chain(vias.iter().map(|&v| (v, half))).chain(on) {
            let to = (p - t.start).vec();
            let far = to.dot(along) / whole;
            let aside = (to.dot(to) - far * far).max(0.0).sqrt();
            if aside <= reach && far > 1000.0 && far < whole - 1000.0 {
                cuts.push((far, p));
            }
        }
        cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
        cuts.dedup_by_key(|c| c.1);
        let mut from = t.start;
        for (_, p) in cuts {
            out.push(Track { start: from, end: p, ..t.clone() });
            from = p;
        }
        out.push(Track { start: from, ..t.clone() });
    }
    out
}

impl Advisor {
    /// One tip for all lines that go to the same memories.
    pub(crate) fn branches(&self) -> Vec<Tip> {
        let mut groups: BTreeMap<Vec<u32>, Vec<&Chain>> = BTreeMap::new();
        for chain in &self.intent.chains {
            groups.entry(chain.memories.iter().map(|r| r.part).collect()).or_default().push(chain);
        }
        groups.values().filter_map(|chains| self.branched(chains)).collect()
    }

    fn branched(&self, chains: &[&Chain]) -> Option<Tip> {
        let mut found: Vec<Branch> = chains.iter().filter_map(|c| self.branch(c)).collect();
        found.sort_by(|a, b| b.length.total_cmp(&a.length));
        let worst = found.first()?;
        let part = |r: PadRef| &*self.roles.part(r).reference;
        let example = chains.iter().find(|c| c.net == worst.net)?;
        let mut way: Vec<&str> = example.pads().map(part).collect();
        way.dedup();
        let says = format!(
            "{} of {} {} a side way of more than {} mm, so long that echoes from there reach all chips. The longest is that of {} to {}, {} mm. Go {}, with side ways as short as you can. Makers of chips ask for {SIDE_WAY} mm.",
            found.len(),
            count(chains.len(), "line"),
            if found.len() == 1 { "has" } else { "have" },
            number(self.longest(example), 0),
            self.name(worst.net),
            self.roles.parts[worst.to as usize].reference,
            number(worst.length, 1),
            way.join(", "),
        );
        let mut chips: Vec<&str> = example.memories.iter().map(|&r| part(r)).collect();
        chips.sort_unstable();
        let title = match chips.len() {
            1..=4 => format!("Commands of {} branch off", list(&chips)),
            n => format!("Commands of {n} memories branch off"),
        };
        let marks = found.iter().map(|b| Mark::line(b.way.clone())).collect();
        let tip = Tip::new("memory-branch", Level::Advice, title).says(says).basis(Basis::Calculated);
        Some(tip.lesson("fly-by").marks(marks))
    }

    /// How long a side way of these commands may be until it does harm, in millimetres.
    fn longest(&self, chain: &Chain) -> f64 {
        let is_first = |m: &&Memory| chain.memories.first().is_some_and(|r| r.part == m.part);
        let kind = self.intent.memories.iter().find(is_first).map_or(MemoryKind::Unknown, |m| m.kind);
        LATE * Bus::Memory(kind).needs().edge / DELAY
    }

    /// The longest side way of a line, if it is too long.
    fn branch(&self, chain: &Chain) -> Option<Branch> {
        let tracks = &self.picture.tracks[chain.net.0 as usize];
        let vias: Vec<Pt> = self.picture.vias[chain.net.0 as usize].iter().map(|v| v.at).collect();
        let ends = &self.ends[chain.net.0 as usize];
        let end = |r: PadRef| -> Option<&End> { ends.iter().find(|e| e.part == r.part) };
        let web = Web::of(&in_pieces(tracks, &vias, ends), ends);
        let first = end(chain.from.or(chain.memories.first().copied())?)?;
        let last = end(chain.end.or(chain.memories.last().copied())?)?;
        let trunk = web.way(&[first], &[last])?;
        let longest = self.longest(chain);
        let mut worst: Option<Branch> = None;
        for &r in &chain.memories {
            let Some(way) = end(r).and_then(|e| web.way(&[e], &[last])) else { continue };
            let meets = way.points.iter().position(|p| trunk.points.contains(p)).unwrap_or(0);
            let points = &way.points[..=meets];
            // On a straight line between bends, as arcs are short here.
            let length: f64 = points.windows(2).map(|w| mm(w[0], w[1])).sum();
            if length > longest && worst.as_ref().is_none_or(|w| w.length < length) {
                worst = Some(Branch { net: chain.net, to: r.part, length, way: points.to_vec() });
            }
        }
        worst
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ecad_board::{Board, Layer};
    use ecad_geom::{MM, pt};

    #[test]
    fn a_track_is_cut_where_others_meet_it() {
        let text = r#"(kicad_pcb (version 20260206) (generator "x") (layers (0 "F.Cu" signal) (2 "B.Cu" signal))
            (segment (start 0 0) (end 10 0) (width 0.2) (layer "F.Cu") (net "A"))
            (segment (start 4 0.05) (end 4 5) (width 0.2) (layer "F.Cu") (net "A"))
            (segment (start 6 0) (end 6 5) (width 0.2) (layer "B.Cu") (net "A")))"#;
        let board = Board::parse(text.to_owned()).unwrap();
        let cut = |vias: &[Pt]| {
            let pieces = in_pieces(&board.tracks, vias, &[]);
            pieces.iter().filter(|t| t.layer == Layer::F_CU).count()
        };
        assert_eq!(cut(&[]), 3);
        assert_eq!(cut(&[pt(6 * MM, 0)]), 4);
    }
}
