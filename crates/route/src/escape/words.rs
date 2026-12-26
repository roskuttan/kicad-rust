//! Says in plain words what came out, and why it is so.

use super::{Escaped, Fate, Idea, What, Why};
use crate::changes::KNOWS_FILLED;
use crate::places::Place;
use ecad_board::{Board, Layer, Pad};
use ecad_geom::format_mm;
use std::collections::BTreeMap;

fn pad_of(board: &Board, place: Place) -> Option<&Pad> {
    let Place::Pad(f, i) = place else { return None };
    board.footprints.get(f as usize)?.pads.get(i as usize)
}

fn several(n: usize, one: &str, more: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { more })
}

/// Pads that stay open for the same reason.
#[derive(Clone, PartialEq, Debug)]
pub struct Trouble {
    pub why: String,
    /// With their numbers and nets, for people.
    pub pads: Vec<(Place, String)>,
}

impl Escaped {
    /// How many pads have a way now, of how many that needed one.
    pub fn count(&self) -> [usize; 2] {
        let needs = |f: &&Fate| !matches!(f, Fate::Alone | Fate::Before);
        let all = self.pads.iter().map(|p| &p.1).filter(needs).count();
        [all - self.open().count(), all]
    }

    /// The outcome in one line.
    pub fn headline(&self) -> String {
        let [done, all] = self.count();
        let pads = match (done, all) {
            (_, 0) => return "nothing to lead out: these pads have a track already, or lead nowhere".to_owned(),
            (1, 1) => "the pad is led out".to_owned(),
            (2, 2) => "both pads are led out".to_owned(),
            _ if done == all => format!("all {all} pads are led out"),
            _ => format!("{done} of {all} pads are led out"),
        };
        match self.vias {
            0 => pads,
            n => format!("{pads}, with {}", several(n, "via", "vias")),
        }
    }

    /// How many tracks lead out on each layer, in the order of the layers that were allowed.
    pub fn by_layer(&self) -> Vec<(Layer, usize)> {
        let count = |l: Layer| self.pads.iter().filter(|(_, f)| matches!(f, Fate::Out(o, _) if *o == l)).count();
        self.layers.iter().map(|&l| (l, count(l))).filter(|c| c.1 > 0).collect()
    }

    /// Where the pads went, and why tracks and vias have these sizes.
    pub fn says(&self, board: &Board) -> Vec<String> {
        let each = |counts: &[(Layer, usize)]| match counts {
            [(l, _)] => format!(" on {}", l.name()),
            all => {
                let each: Vec<String> = all.iter().map(|(l, n)| format!("{n} on {}", l.name())).collect();
                format!(": {}", each.join(", "))
            }
        };
        let mut out = Vec::new();
        if self.count()[0] > 0 {
            let layers = self.by_layer();
            let total: usize = layers.iter().map(|l| l.1).sum();
            if total > 0 {
                out.push(format!("{} past the last pads{}", several(total, "track leads", "tracks lead"), each(&layers)));
            }
            let mut down: BTreeMap<Layer, usize> = BTreeMap::new();
            for (_, fate) in &self.pads {
                if let Fate::Down(l) = fate {
                    *down.entry(*l).or_default() += 1;
                }
            }
            if !down.is_empty() {
                let down: Vec<_> = down.into_iter().collect();
                let total = down.iter().map(|d| d.1).sum();
                out.push(format!("{} net fills{}", several(total, "pad goes to copper that its", "pads go to copper that their"), each(&down)));
            }
            if self.went_farther {
                out.push(format!("it ends {:.1} mm past the last pads, as vias find room there for more pads", f64::from(self.reach) / 1e6));
            }
            let [near, inner] = self.widths;
            let usual = self.usual.0;
            let sizes = match near == inner {
                true => format!("tracks {} mm wide", format_mm(near)),
                false => format!("tracks {} mm wide at the pads and {} mm on the other layers", format_mm(near), format_mm(inner)),
            };
            out.push(if self.is_wished[0] {
                format!("{sizes}, as you chose")
            } else if near == usual && inner == usual {
                format!("{sizes}, as the project asks for these nets")
            } else if near.max(inner) <= usual {
                format!("{sizes}, as {} mm has no room between the pads", format_mm(usual))
            } else {
                format!("{sizes}, as the project asks for some of these nets")
            });
        }
        if self.vias > 0 {
            let size = |(d, h)| format!("{} mm with a hole of {} mm", format_mm(d), format_mm(h));
            let sizes = format!("vias of {}", size(self.via));
            out.push(if self.is_wished[1] {
                format!("{sizes}, as you chose")
            } else if self.via == self.usual.1 {
                format!("{sizes}, as the project asks for these nets")
            } else if self.via.0 < self.usual.1.0 {
                format!("{sizes}, as {} mm leaves no room between the pads for them and for tracks", format_mm(self.usual.1.0))
            } else {
                format!("{sizes}, as the project asks for some of these nets")
            });
            let filled = self.changes.added.iter().filter(|a| a.is_filled).count();
            if filled > 0 {
                let mut line = format!("{} in a pad: the factory has to fill and cap them, which costs more", several(filled, "via stands", "vias stand"));
                if board.version < KNOWS_FILLED {
                    line += ". This board file is too old to say so by itself, so tell the factory";
                }
                out.push(line);
            }
        }
        let (width, via) = self.least;
        if self.widths.iter().any(|&w| w < width) {
            out.push(format!("the rules ask for tracks of {} mm at least", format_mm(width)));
        }
        if self.vias > 0 && (self.via.0 < via.0 || self.via.1 < via.1) {
            let (d, h) = (format_mm(via.0), format_mm(via.1));
            out.push(format!("the rules ask for vias of {d} mm with a hole of {h} mm at least"));
        }
        let count = |fate: Fate| self.pads.iter().filter(|p| p.1 == fate).count();
        let (before, alone) = (count(Fate::Before), count(Fate::Alone));
        if before > 0 {
            out.push(format!("{} a track, a via or a hole already", several(before, "pad has", "pads have")));
        }
        if alone > 0 {
            out.push(format!("{} connected to nothing else", several(alone, "pad is", "pads are")));
        }
        out
    }

    /// Each pad that stays open with its net, together with those that have the same reason.
    pub fn troubles(&self, board: &Board) -> Vec<Trouble> {
        let mut by_reason: BTreeMap<u8, Trouble> = BTreeMap::new();
        for (place, why) in self.open() {
            let Some(pad) = pad_of(board, place) else { continue };
            let net = board.nets.get(pad.net.0 as usize).map_or("", |n| n.as_str());
            let new = || Trouble { why: self.reason(why), pads: Vec::new() };
            by_reason.entry(why as u8).or_insert_with(new).pads.push((place, format!("{} ({net})", pad.number)));
        }
        by_reason.into_values().collect()
    }

    /// Why pads stay open.
    fn reason(&self, why: Why) -> String {
        match why {
            Why::NoVia => format!(
                "the via takes {} mm, and between the pads there is room for {:.2} mm",
                format_mm(self.via.0),
                f64::from(self.room / 10_000) / 100.0
            ),
            Why::Blocked => "what is on the board already is in the way".to_owned(),
            Why::Full => format!(
                "all ways between the pads are taken on {}",
                self.layers.iter().map(|l| l.name()).collect::<Vec<_>>().join(", ")
            ),
        }
    }
}

impl Escaped {
    /// What to do if none of the ideas leads out more.
    pub fn last_word(&self) -> &'static str {
        if self.open().all(|(_, why)| why == Why::Blocked) {
            "other ways were tried too, and none leads out more. Tracks near these pads would have to go first"
        } else {
            "other ways were tried too, and none leads out more. More layers or smaller gaps in the rules would help"
        }
    }
}

impl Idea {
    /// What would help, and what it costs.
    pub fn says(&self) -> String {
        let left = match self.open {
            0 => "all pads get out".to_owned(),
            n => format!("only {} open", several(n, "pad stays", "pads stay")),
        };
        match self.what {
            What::ViasInPads => format!("with vias in the pads {left}, but the factory has to fill and cap them, which costs more"),
            What::OwnVia => format!("with vias that fit between these pads {left}"),
            What::OwnWidth => format!("with tracks that fit between these pads {left}"),
            What::AllLayers => format!("with tracks on all layers {left}"),
        }
    }
}
