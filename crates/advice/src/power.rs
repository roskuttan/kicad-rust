//! Whether the tracks of supplies are wide enough for the current they may have to carry.
//!
//! How much each part takes is not known, only how much a regulator gives at most, or a fuse lets
//! through. So a track is judged by the current that it has to carry however the parts share it:
//! the least of what flows there while any one of them takes everything. That is all of the current
//! where the supply starts, and less or nothing behind a branch.

use crate::copper::{Copper, Stretch};
use crate::impedance::WARMING;
use crate::run::part;
use crate::text::{number, size};
use crate::{Advisor, mm};
use ecad_board::{Board, Layer, NetId, Track};
use ecad_geom::{MM, Nm, Pt, format_mm};
use ecad_guide::{Basis, Fix, Level, Mark, Tip};
use ecad_intent::{AmpsFrom, Feed};
use ecad_roles::{Kind, NetKind, PadRef};
use ecad_schematic::PinKind;
use ecad_sexpr::NodeId;
use ecad_signal::current::Bar;
use std::collections::HashMap;

/// So many degrees warmer than the rest of the board is too warm for a track. Usual tables are made
/// for 10 to 20.
pub(crate) const HOT: f64 = 20.0;
/// The part of a supply that may be lost on the way to all that it feeds.
const LOSS: f64 = 0.05;
/// A track that is made wider may stay as it is this close to its ends, in millimetres, where
/// other pads are next to it, if it stays cool there.
const NECK: f64 = 8.0;

/// A current in the copper that it has to go through.
pub(crate) struct Load {
    /// In each stretch of [`Copper::stretches`], in amperes.
    pub amps: Vec<f64>,
    /// What is lost on the way to the part that gets least, and its pad there, in volts.
    loss: (f64, PadRef),
}

/// Tracks behind each other that are too thin.
struct Thin<'a> {
    stretches: Vec<(&'a Stretch, f64)>,
    /// How much warmer they get than what is around them.
    warming: f64,
}

/// A track that all gets a new width, or gives way to pieces of different width. Without pieces it
/// stays as it is.
struct Widened {
    node: NodeId,
    layer: Layer,
    is_whole: bool,
    pieces: Vec<(Pt, Pt, Nm)>,
}

impl Advisor {
    /// Tips about supplies. `board` is the one that this was made for.
    pub(crate) fn supplies(&self, board: &Board) -> Vec<Tip> {
        let mut tips: Vec<(f64, Tip)> = Vec::new();
        let nets = (0..self.intent.nets.len() as u32).map(NetId);
        tips.extend(nets.filter_map(|net| self.supply(board, net)));
        tips.sort_by(|a, b| b.0.total_cmp(&a.0));
        tips.into_iter().map(|t| t.1).collect()
    }

    /// One tip for a supply, about the worst of it, and how bad that is.
    pub(crate) fn supply(&self, board: &Board, net: NetId) -> Option<(f64, Tip)> {
        let feeds = &self.intent.net(net).feeds;
        let most = feeds.iter().map(|f| f.amps).fold(0.0, f64::max);
        if most == 0.0 || !self.may_be_thin(net, most) {
            return None;
        }
        let mut copper = self.copper(board, net)?;
        let all = feeds.iter().filter_map(|feed| self.thin(&mut copper, net, feed));
        all.max_by(|a, b| a.0.total_cmp(&b.0))
    }

    pub(crate) fn bar(&self, track: &Track) -> Bar {
        Bar {
            width: f64::from(track.width) / f64::from(MM),
            thickness: self.lines.stack.thickness(track.layer),
            is_inner: !matches!(track.layer, Layer::F_CU | Layer::B_CU),
        }
    }

    /// Whether any track of a net could be too thin if it carried all of the current.
    fn may_be_thin(&self, net: NetId, amps: f64) -> bool {
        let tracks = &self.picture.tracks[net.0 as usize];
        let lost: f64 =
            tracks.iter().map(|t| amps * self.bar(t).ohms_per_mm(20.0) * mm(t.start, t.end)).sum();
        tracks.iter().any(|t| self.bar(t).warming(amps) > HOT)
            || self.intent.net(net).volts.is_some_and(|v| lost > v * LOSS)
    }

    /// How bad the way of a current is, compared with what is bearable, and a tip about it.
    fn thin(&self, copper: &mut Copper, net: NetId, feed: &Feed) -> Option<(f64, Tip)> {
        let volts = self.intent.net(net).volts;
        let load = self.load(copper, net, feed, true)?;
        let hot = hottest(copper, &load.amps);
        let warm = hot.as_ref().map_or(0.0, |h| h.warming / HOT);
        let lost = volts.map_or(0.0, |v| load.loss.0 / (v * LOSS));
        if warm.max(lost) <= 1.0 {
            return None;
        }
        let supply = self.name(net);
        let amps = format!("{} A", number(feed.amps, if feed.amps < 1.0 { 2 } else { 1 }));
        let who = match feed.from {
            AmpsFrom::Fuse(f) => format!("{} lets {amps} through.", self.part(f)),
            AmpsFrom::Regulator(r) => format!("{} gives up to {amps}.", self.part(r)),
            AmpsFrom::Told => format!("It carries up to {amps}."),
        };
        // What all of the current goes through is where wider tracks help.
        let main: Vec<(&Stretch, f64)> = match hot {
            Some(hot) if warm >= lost => hot.stretches,
            _ => {
                let all = copper.stretches.iter().zip(load.amps.iter().copied());
                all.filter(|(_, a)| *a > 0.5 * feed.amps).collect()
            }
        };
        let thinnest = main.iter().min_by(|a, b| a.0.bar.width.total_cmp(&b.0.bar.width))?;
        let width = (thinnest.0.bar.width * f64::from(MM)).round() as Nm;
        // Twice as wide loses half as much.
        let for_loss = f64::from(width) * (lost * 1.25).max(1.0);
        let needed = self.needed(&main).max(round_up(for_loss));
        let mut says = who;
        if warm >= lost {
            says += &format!(
                " A track {} wide then gets about {} °C warmer than the board.",
                size(width),
                number(warm * HOT, 0)
            );
        } else {
            let (loss, volts) = (load.loss.0, volts.unwrap_or(f64::MAX));
            says += &format!(
                " Of {} V, {} V are then lost on the way to {}.",
                number(volts, 2),
                number(loss, 2),
                self.part(load.loss.1.part)
            );
        }
        let least = round_up(f64::from(width) * lost);
        let wide = self.widen(net, &main, needed, least);
        says += &match &wide {
            Some((width, _)) if *width == needed => format!(" {} is right for this.", size(needed)),
            Some((width, _)) => format!(" There is room for {}, which is enough.", size(*width)),
            None if needed > 2 * MM => {
                format!(" It needs {}, so better pour an area of copper.", size(needed))
            }
            None => format!(" It needs {}, and there is no room for that here.", size(needed)),
        };
        let mut nodes: Vec<NodeId> = main.iter().map(|s| s.0.track).collect();
        nodes.dedup();
        let marks = main.iter().map(|s| Mark::line(s.0.points.clone()).on(s.0.layer));
        let tip =
            Tip::new("thin-supply", Level::Advice, format!("{supply} is too thin for {amps}"));
        let tip = tip.says(says).basis(Basis::Calculated).lesson("current").about(nodes);
        Some((warm.max(lost), Tip { fix: wide.map(|w| w.1), ..tip.marks(marks.collect()) }))
    }

    pub(crate) fn part(&self, part: u32) -> &str {
        &self.roles.parts[part as usize].reference
    }

    /// The width that keeps these tracks cool.
    fn needed(&self, stretches: &[(&Stretch, f64)]) -> Nm {
        let widths = stretches.iter().map(|(s, amps)| s.bar.width_for(*amps, WARMING));
        round_up(widths.fold(0.0, f64::max) * f64::from(MM))
    }

    /// Makes tracks as wide as needed, or as wide as there is room if that keeps them cool and is
    /// not less than `least`.
    fn widen(
        &self,
        net: NetId,
        stretches: &[(&Stretch, f64)],
        needed: Nm,
        least: Nm,
    ) -> Option<(Nm, Fix)> {
        let of_net = &self.picture.tracks[net.0 as usize];
        let mut tracks: Vec<(&Track, f64)> = Vec::new();
        for (s, amps) in stretches {
            let track = of_net.iter().find(|t| t.node == s.track)?;
            match tracks.iter_mut().find(|t| t.0.node == track.node) {
                Some(t) => t.1 = t.1.max(*amps),
                None => tracks.push((track, *amps)),
            }
        }
        for tenths in [10, 9, 8, 7, 6] {
            let width = (needed / 10 * tenths + MM / 40) / (MM / 20) * (MM / 20);
            let good = |(t, amps): &(&Track, f64)| {
                let bar = Bar { width: f64::from(width) / f64::from(MM), ..self.bar(t) };
                bar.warming(*amps) < HOT
            };
            if width < least || !tracks.iter().all(good) {
                return None;
            }
            // A rule of the board has the last word.
            let ruled = |t: &(&Track, f64)| self.ruled.get(&(net, t.0.layer));
            if tracks.iter().filter_map(ruled).any(|r| !r.width.is_met_by(width)) {
                continue;
            }
            let wide: Option<Vec<Widened>> =
                tracks.iter().map(|t| self.widened(t.0, t.1, width)).collect();
            let Some(wide) = wide else { continue };
            let label = format!("Make it {} wide", size(width));
            let net = self.names[net.0 as usize].clone();
            let change = move |e: &mut ecad_board::Edit| {
                for t in &wide {
                    if t.is_whole {
                        e.set_width(t.node, width)?;
                        continue;
                    }
                    for (a, b, width) in &t.pieces {
                        let point = |p: &Pt| format!("{} {}", format_mm(p.x), format_mm(p.y));
                        let layer = e.layer_name(t.layer);
                        let new = e.add(&format!(
                            "(segment (start {}) (end {}) (width {}) (layer {layer:?}))",
                            point(a),
                            point(b),
                            format_mm(*width)
                        ))?;
                        e.set_net(new, &net)?;
                        e.join_group(new, t.node)?;
                    }
                    if !t.pieces.is_empty() {
                        e.delete(&[t.node])?;
                    }
                }
                Ok(())
            };
            return Some((width, Fix::board(&label, change)));
        }
        None
    }

    /// A track with another width, thin near its ends if it has to be.
    fn widened(&self, t: &Track, amps: f64, width: Nm) -> Option<Widened> {
        let piece = |a, b| crate::picture::Piece { net: t.net, layer: 0, a, b, width };
        let fits = |a, b| self.room.takes_width(&piece(a, b), t.layer, width, &[t.net]);
        let with = |is_whole, pieces| Widened { node: t.node, layer: t.layer, is_whole, pieces };
        if t.width >= width {
            return Some(with(false, Vec::new()));
        }
        let points = crate::run::points(t);
        if points.windows(2).all(|p| fits(p[0], p[1])) {
            return Some(with(true, Vec::new()));
        }
        if t.arc().is_some() {
            return None;
        }
        let length = mm(t.start, t.end);
        let bar = self.bar(t);
        let necks = (0..=(NECK / 0.1) as usize).map(|i| i as f64 * 0.1);
        let necks =
            necks.take_while(|&s| s < length / 2.0 && bar.neck_warming(amps, s) < HOT / 2.0);
        let cut = |from: f64, to: f64| match part(&[t.start, t.end], from, to).as_slice() {
            [a, .., b] => Some((*a, *b)),
            _ => None,
        };
        let middle = length / 2.0;
        let (_, at) = cut(0.0, middle)?;
        let from = necks.clone().find(|&s| cut(s, middle).is_some_and(|c| fits(c.0, at)))?;
        let to = necks.clone().find(|&s| cut(middle, length - s).is_some_and(|c| fits(at, c.1)))?;
        let (a, b) = cut(from, length - to)?;
        let pieces = [(t.start, a, t.width), (a, b, width), (b, t.end, t.width)];
        Some(with(false, pieces.into_iter().filter(|p| p.0 != p.1).collect()))
    }

    /// What the current of a feed does to the copper on its way. `None` if nothing is joined to
    /// it, and with `only_bad` as soon as it is clear that nothing gets too warm and little is lost.
    pub(crate) fn load(
        &self,
        copper: &mut Copper,
        net: NetId,
        feed: &Feed,
        only_bad: bool,
    ) -> Option<Load> {
        // The pads of the part share the current as they like.
        let own: Vec<u32> = feed.pads.iter().filter_map(|p| copper.pads.get(p)).copied().collect();
        let (&first, rest) = own.split_first()?;
        rest.iter().for_each(|&n| copper.web.join(first, n));
        let solver = copper.web.around(first);
        let regulator = match feed.from {
            AmpsFrom::Regulator(r) => Some(r),
            _ => None,
        };
        let part = feed.pads[0].part;
        let takers = self.roles.nets[net.0 as usize].pads.iter().copied();
        let takers = takers.filter(|r| {
            // A regulator also has a pin that only looks at what comes out.
            r.part != part && Some(r.part) != regulator && self.takes_current(*r)
        });
        let mut takers: Vec<(u32, PadRef)> =
            takers.filter_map(|r| Some((solver.place(copper.pads[&r])?, r))).collect();
        takers.sort_unstable();
        takers.dedup_by_key(|t| t.0);
        if takers.iter().any(|t| t.0 == 0) {
            return None;
        }
        let bars = &copper.web.bars;
        let mut least: Vec<Option<f64>> = vec![None; bars.len()];
        let mut losses = vec![f64::MAX; takers.len()];
        let ends: Vec<_> = bars.iter().map(|b| (solver.place(b.0), solver.place(b.1))).collect();
        let bearable = self.intent.net(net).volts.map_or(f64::MAX, |v| v * LOSS);
        let mut load = None;
        for &(place, _) in &takers {
            let volts = solver.volts(place);
            for ((least, bar), ends) in least.iter_mut().zip(bars).zip(&ends) {
                let &(Some(a), Some(b)) = ends else { continue };
                let amps = (volts[a as usize] - volts[b as usize]) / bar.2;
                *least = Some(match *least {
                    None => amps,
                    Some(before) if before * amps <= 0.0 => 0.0,
                    Some(before) if before.abs() < amps.abs() => before,
                    Some(_) => amps,
                });
            }
            for (loss, taker) in losses.iter_mut().zip(&takers) {
                *loss = loss.min(volts[0] - volts[taker.0 as usize]);
            }
            let through = |s: &Stretch| least[s.number].map_or(0.0, |a| a.abs() * feed.amps);
            let amps: Vec<f64> = copper.stretches.iter().map(through).collect();
            let most = losses.iter().zip(&takers).max_by(|a, b| a.0.total_cmp(b.0))?;
            let loss = (most.0 * feed.amps, most.1.1);
            let is_hot = |(s, amps): (&Stretch, &f64)| s.bar.warming(*amps) > HOT;
            if only_bad && loss.0 <= bearable && !copper.stretches.iter().zip(&amps).any(is_hot) {
                return None;
            }
            load = Some(Load { amps, loss });
        }
        load
    }

    /// Whether a part may take much current at a pad.
    fn takes_current(&self, r: PadRef) -> bool {
        use Kind::*;
        let (part, pad) = (self.roles.part(r), self.roles.pad(r));
        match part.kind {
            Capacitor | Crystal | Led | Protection | TestPoint | MountingHole | Fiducial
            | Graphic => false,
            Resistor => part.value.is_some_and(|v| v <= 1.0),
            Diode => !part.pads.iter().any(|p| self.roles.kind(p.net) == NetKind::Ground),
            Transistor => {
                !matches!(pad.function.to_uppercase().as_str(), "G" | "B" | "GATE" | "BASE")
            }
            _ => !matches!(
                pad.pin,
                Some(
                    PinKind::Input
                        | PinKind::Bidirectional
                        | PinKind::TriState
                        | PinKind::OpenCollector
                )
            ),
        }
    }
}

/// In steps of 0.05 mm, as people do.
fn round_up(width: f64) -> Nm {
    (width / 50_000.0).ceil() as Nm * 50_000
}

/// The tracks that get warmest, taken together with those behind and before them that are too warm
/// as well. Short ones between wide copper stay cool, however thin they are.
fn hottest<'a>(copper: &'a Copper, amps: &[f64]) -> Option<Thin<'a>> {
    let all = copper.stretches.iter().zip(amps.iter().copied());
    let hot: Vec<(&Stretch, f64)> = all.filter(|(s, a)| s.bar.warming(*a) > HOT).collect();
    // Vias lead heat on to the next track, so they join tracks as well.
    let mut group: Vec<usize> = (0..hot.len()).collect();
    let mut at: HashMap<u32, usize> = HashMap::new();
    let mut through: HashMap<u32, u32> = HashMap::new();
    let web = &copper.web;
    for &(_, _, number) in &copper.vias {
        let (a, b) = (web.root(web.bars[number].0), web.root(web.bars[number].1));
        let first = through.get(&a).copied().unwrap_or(a);
        through.insert(b, first);
    }
    let root = |group: &[usize], mut i: usize| {
        while group[i] != i {
            i = group[i];
        }
        i
    };
    for (i, (s, _)) in hot.iter().enumerate() {
        let bar = web.bars[s.number];
        for end in [bar.0, bar.1] {
            let end = web.root(end);
            let end = through.get(&end).copied().unwrap_or(end);
            match at.get(&end) {
                Some(&j) => {
                    let (a, b) = (root(&group, i), root(&group, j));
                    group[a.max(b)] = a.min(b);
                }
                None => {
                    at.insert(end, i);
                }
            }
        }
    }
    let groups = (0..hot.len()).filter(|&i| group[i] == i).map(|first| {
        let own = (0..hot.len()).filter(|&i| root(&group, i) == first);
        let stretches: Vec<(&Stretch, f64)> = own.map(|i| hot[i]).collect();
        let length: f64 = stretches.iter().map(|s| s.0.length).sum();
        let warming = stretches.iter().map(|(s, a)| s.bar.neck_warming(*a, length));
        Thin { warming: warming.fold(0.0, f64::max), stretches }
    });
    groups.max_by(|a, b| a.warming.total_cmp(&b.warming)).filter(|t| t.warming > HOT)
}
