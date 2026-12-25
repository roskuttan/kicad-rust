//! Fast signals: gaps in their planes, changes of layer, and pairs of unequal length. What their
//! tracks should measure is in [`crate::impedance`].

use crate::around::{self, Around, Loss, Way};
use crate::picture::{Hole, Piece};
use crate::run::{Run, runs};
use crate::text::{count, number};
use crate::{Advisor, mm, route};
use ecad_board::{Layer, NetId, Track};
use ecad_geom::{MM, Pt, format_mm};
use ecad_guide::{Basis, Fix, Level, Mark, Tip};
use ecad_intent::{Bus, Needs};
use ecad_signal::current::{Barrel, PLATING};
use rayon::prelude::*;

/// The part of a signal that may be thrown back by one flaw before it is worth a word. Receivers
/// bear noise of ten to fifteen per cent of the swing.
pub(crate) const FLAW: f64 = 0.1;
/// The same for clocks. They repeat, so all their noise is at a few frequencies, where it is found
/// when a device is tested for what it sends out.
const CLOCK_FLAW: f64 = 0.05;
/// The usual delay, where it need not be exact, in picoseconds per millimetre.
pub(crate) const DELAY: f64 = 6.0;
/// The impedance of most tracks, where it need not be exact.
pub(crate) const OHMS: f64 = 50.0;

/// The copper of a net that is looked at.
#[derive(Clone, Copy)]
pub(crate) struct Net<'a> {
    pub net: NetId,
    pub tracks: &'a [Track],
    pub vias: &'a [Hole],
    /// The other line of its pair, once that has tracks.
    pub partner: Option<Partner<'a>>,
}

#[derive(Clone, Copy)]
pub(crate) struct Partner<'a> {
    pub net: NetId,
    pub pieces: &'a [Piece],
    pub vias: &'a [Hole],
}

pub(crate) struct Path {
    pub run: Run,
    pub around: Around,
}

/// A place where the current below a signal has a bad time.
struct Trouble {
    /// The part of the signal that is thrown back.
    part: f64,
    at: Pt,
    title: String,
    says: String,
    marks: Vec<Mark>,
    fix: Option<Fix>,
}

impl Advisor {
    pub(crate) fn signals(&self, tips: &mut Vec<Tip>) {
        let nets: Vec<NetId> = (0..self.names.len() as u32).map(NetId).collect();
        let of_net = |&net: &NetId| {
            let mut tips = Vec::new();
            let tracks = &self.picture.tracks[net.0 as usize];
            if self.intent.net(net).bus.is_fast() && !tracks.is_empty() {
                let vias = &self.picture.vias[net.0 as usize];
                self.signal(Net { net, tracks, vias, partner: self.partner(net) }, &mut tips);
            }
            tips
        };
        tips.par_extend(nets.par_iter().flat_map_iter(of_net));
        for (p, n) in self.intent.pairs() {
            tips.extend(self.skew(p, n));
        }
    }

    /// The other line of a pair as it is on the board.
    pub(crate) fn partner(&self, net: NetId) -> Option<Partner<'_>> {
        let net = self.intent.net(net).partner?;
        let pieces = self.picture.pieces[net.0 as usize].as_slice();
        let vias = self.picture.vias[net.0 as usize].as_slice();
        (!pieces.is_empty()).then_some(Partner { net, pieces, vias })
    }

    /// Tips about the copper of one net.
    pub(crate) fn signal(&self, net: Net<'_>, tips: &mut Vec<Tip>) {
        let paths = runs(net.tracks).into_iter().filter_map(|run| {
            let around = Around::of(&self.picture, &self.lines.stack, &run)?;
            Some(Path { run, around })
        });
        let paths: Vec<Path> = paths.collect();
        let losses = paths.iter().flat_map(|path| {
            let all = around::losses(&self.picture, &self.lines.stack, &path.run, &path.around);
            all.into_iter().filter_map(|loss| self.gap(&net, path, &loss))
        });
        tips.extend(together("plane-gap", "return-path", losses.collect()));
        let changes = net.vias.iter().filter_map(|via| self.change(&net, via, &paths));
        tips.extend(together("return-via", "return-path", changes.collect()));
        tips.extend(self.mismatch(&net, &paths));
    }

    /// The net with what it carries, such as `D+ (USB 2.0)`.
    pub(crate) fn full_name(&self, net: NetId) -> String {
        format!("{} ({})", self.name(net), self.needs(net).name)
    }

    pub(crate) fn needs(&self, net: NetId) -> Needs {
        self.intent.net(net).bus.needs()
    }

    /// The part of a signal that may be lost at one place of its return path.
    pub(crate) fn bearable(&self, net: NetId) -> f64 {
        let is_clock = matches!(self.intent.net(net).bus, Bus::Clock | Bus::ClockPair);
        if is_clock { CLOCK_FLAW } else { FLAW }
    }

    fn gap(&self, net: &Net<'_>, path: &Path, loss: &Loss) -> Option<Trouble> {
        let needs = self.needs(net.net);
        let width = f64::from(path.run.width) * 1e-6;
        let aside = loss.detour.aside();
        let over = around::over(&path.run, &loss.gap);
        let part = if has_partner_near(net, path, &over) {
            // The two currents of a pair turn around into each other at the brim. What is left is a
            // stretch with a higher impedance.
            0.2 * (2.0 * loss.gap.length() * DELAY / needs.edge).min(1.0)
        } else {
            around::thrown_back(around::slot_inductance(aside, width), OHMS, needs.edge)
        };
        let (exit, entry) = (loss.gap.exit.as_ref()?, loss.gap.entry.as_ref()?);
        if part < self.bearable(net.net) {
            return None;
        }
        let way = match loss.detour {
            Way::Around(d) => vec![exit.at, d.over, entry.at],
            Way::Through { first, second, .. } => vec![exit.at, first, second, entry.at],
            Way::Cap { at, .. } => vec![exit.at, at, entry.at],
            Way::None => Vec::new(),
        };
        let at = over.get(over.len() / 2).copied().unwrap_or(exit.at);
        let mut marks = vec![Mark::line(over).on(path.run.layer)];
        if !way.is_empty() {
            marks.push(Mark::line(way).on(self.picture.layers[loss.layer]));
        }
        let (name, before, after) =
            (self.full_name(net.net), self.name(exit.net), self.name(entry.net));
        let own = self.name(net.net);
        let far = number(aside, 0);
        let (title, says) = if exit.net == entry.net {
            let way = match loss.detour {
                Way::None => "finds no way across here".to_owned(),
                _ => format!("has to go {far} mm around here"),
            };
            (
                format!("{own} crosses a gap in {before}"),
                format!(
                    "The return current of {name} {way}, which makes noise. Cross where {before} is whole, or close the gap."
                ),
            )
        } else {
            let way = match loss.detour {
                Way::None => "finds no way".to_owned(),
                _ => format!("has to go {far} mm aside"),
            };
            (
                format!("{own} crosses between two planes"),
                format!(
                    "The return current of {name} {way} from {before} to {after} here. Stay over one of them, or put a capacitor between them beside the track."
                ),
            )
        };
        Some(Trouble { part, at, title, says, marks, fix: None })
    }

    /// Where a signal goes to another layer with other planes, its current needs a way there too.
    fn change(&self, net: &Net<'_>, via: &Hole, paths: &[Path]) -> Option<Trouble> {
        /// How far to look for a way.
        const LIMIT: f64 = 25.0;
        let (needs, bearable) = (self.needs(net.net), self.bearable(net.net));
        if net.partner.is_some_and(|p| p.vias.iter().any(|v| mm(v.at, via.at) < 3.0)) {
            // The currents of a pair turn around into each other.
            return None;
        }
        // Behind a short stub, as below a chip, there is no current to speak of.
        let least = 10f64.min(needs.edge / (6.0 * DELAY));
        let is_here = |p: &&Path| p.run.points.contains(&via.at) && p.run.length > least;
        let here: Vec<&Path> = paths.iter().filter(is_here).collect();
        let mut worst: Option<Change> = None;
        for (i, a) in here.iter().enumerate() {
            for b in &here[i + 1..] {
                let shares =
                    a.around.planes().any(|p| b.around.planes().any(|q| p.layer == q.layer));
                if a.around.layer == b.around.layer || shares {
                    continue;
                }
                let (Some(p), Some(q)) = (a.around.main(), b.around.main()) else { continue };
                let under = |path: &Path, layer: usize| {
                    let from_start = path.run.points.first() == Some(&via.at);
                    let length = path.run.length;
                    let at =
                        |d: f64| if from_start { d.min(length) } else { (length - d).max(0.0) };
                    [0.5, 1.0, 2.0, 5.0].iter().find_map(|&d| {
                        let (p, _) = around::at_place(&path.run.points, at(d))?;
                        self.picture.sheets[layer].net_at(p)
                    })
                };
                let (Some(m), Some(n)) = (under(a, p.layer), under(b, q.layer)) else { continue };
                let away = if m == n {
                    self.picture.hole(via.at, m, (p.layer, q.layer), LIMIT).map(|h| h.0)
                } else {
                    self.picture.cap(via.at, m, n, LIMIT).map(|c| c.0 + 1.0)
                };
                let (from, to) = (self.picture.layers[p.layer], self.picture.layers[q.layer]);
                let length = self.lines.stack.distance(from, to).unwrap_or(1.0);
                let barrel = Barrel { hole: f64::from(via.drill) * 1e-6, plating: PLATING, length };
                let part =
                    |away: f64| around::thrown_back(barrel.loop_inductance(away), OHMS, needs.edge);
                let change = Change {
                    part: part(away.unwrap_or(LIMIT)),
                    away,
                    enough: [5.0, 3.0, 2.0, 1.5]
                        .into_iter()
                        .find(|&d| part(d) < bearable)
                        .unwrap_or(1.0),
                    layers: [p.layer, q.layer],
                    nets: [m, n],
                };
                if worst.as_ref().is_none_or(|w| change.part > w.part) {
                    worst = Some(change);
                }
            }
        }
        let worst = worst.filter(|w| w.part >= bearable)?;
        let (name, [m, n]) = (self.full_name(net.net), worst.nets.map(|n| self.name(n)));
        let far = match worst.away {
            Some(d) => {
                format!("the nearest way for its return current is {} mm away", number(d, 0))
            }
            None => "its return current finds no way along".to_owned(),
        };
        let near = number(worst.enough, 1);
        if worst.nets[0] != worst.nets[1] {
            let says = format!(
                "{name} changes from over {m} to over {n} here, and {far}. Put a capacitor between {m} and {n} within {near} mm, or stay near one of them."
            );
            let title = format!("The return current of {} cannot follow", self.name(net.net));
            return Some(Trouble {
                part: worst.part,
                at: via.at,
                title,
                says,
                marks: vec![Mark::point(via.at)],
                fix: None,
            });
        }
        let says = format!(
            "{name} changes layers here, but {far}. A {m} via within {near} mm lets it follow."
        );
        let fits = |p: Pt| {
            worst.layers.iter().all(|&l| self.picture.sheets[l].net_at(p) == Some(worst.nets[0]))
        };
        let place = self.room.for_via(worst.nets[0], via.at, worst.enough.min(3.0), fits);
        let fix = place.map(|at| self.add_via(worst.nets[0], at));
        let title = format!("{} needs a {m} via beside it", self.name(net.net));
        Some(Trouble {
            part: worst.part,
            at: via.at,
            title,
            says,
            marks: vec![Mark::point(via.at)],
            fix,
        })
    }

    fn add_via(&self, net: NetId, at: Pt) -> Fix {
        let sizes = self.room.sizes(net);
        let point = format!("{} {}", format_mm(at.x), format_mm(at.y));
        let (size, drill) = (format_mm(sizes.via), format_mm(sizes.drill));
        let name = self.names[net.0 as usize].clone();
        let add = move |e: &mut ecad_board::Edit| {
            let [front, back] =
                [Layer::F_CU, Layer::B_CU].map(|l| format!("{:?}", e.layer_name(l)));
            let text =
                format!("(via (at {point}) (size {size}) (drill {drill}) (layers {front} {back}))");
            let via = e.add(&text)?;
            e.set_net(via, &name)
        };
        Fix::board(&format!("Add a {} via", self.name(net)), add).with_ghost(vec![Mark::point(at)])
    }

    /// Whether one line of a pair is longer than the other, over all nets that carry the signal.
    fn skew(&self, p: NetId, n: NetId) -> Option<Tip> {
        let bus = self.intent.net(p).bus;
        let needs = bus.needs();
        if needs.skew <= 0.0 || !bus.is_fast() || self.intent.line(p).first() != Some(&p) {
            return None;
        }
        let of = |net: NetId| {
            (self.picture.tracks[net.0 as usize].as_slice(), self.ends[net.0 as usize].as_slice())
        };
        let mut total = 0.0;
        for &p in self.intent.line(p) {
            let Some(n) = self.intent.net(p).partner else { continue };
            if !(of(p).0.is_empty() && of(n).0.is_empty()) {
                total += route::longer(&self.roles, of(p), of(n))?;
            }
        }
        let late = total.abs() * DELAY;
        if late <= needs.skew {
            return None;
        }
        let (longer, shorter) = if total > 0.0 { (p, n) } else { (n, p) };
        let says = format!(
            "{} is {} mm longer than {}, so it arrives {} ps later. {} takes {} ps, which is {} mm. Add a small detour to the shorter one.",
            self.name(longer),
            number(total.abs(), 1),
            self.name(shorter),
            number(late, 0),
            needs.name,
            number(needs.skew, 0),
            number(needs.skew / DELAY, 1),
        );
        let nodes = |net: NetId| of(net).0.iter().map(|t| t.node);
        let title = format!("{} and {} are not equally long", self.name(p), self.name(n));
        let tip = Tip::new("pair-skew", Level::Advice, title).says(says).basis(Basis::Calculated);
        Some(tip.lesson("pairs").about(nodes(shorter).chain(nodes(longer))))
    }
}

struct Change {
    part: f64,
    /// To the nearest way for the current, in millimetres.
    away: Option<f64>,
    /// How near it would have to be.
    enough: f64,
    layers: [usize; 2],
    nets: [NetId; 2],
}

/// Makes one tip of what is wrong at several places of a net. The worst one speaks for all.
fn together(key: &'static str, lesson: &'static str, all: Vec<Trouble>) -> Option<Tip> {
    let others = all.len().saturating_sub(1);
    let marks = all.iter().flat_map(|t| t.marks.clone()).collect();
    let worst = all.into_iter().max_by(|a, b| a.part.total_cmp(&b.part))?;
    let more = match others {
        0 => String::new(),
        n => format!(" The same net has {}.", count(n, "more such place")),
    };
    let tip = Tip::new(key, Level::Advice, worst.title).says(worst.says + &more).at(worst.at);
    let tip = tip.basis(Basis::Calculated).lesson(lesson).marks(marks);
    Some(Tip { fix: worst.fix, ..tip })
}

/// Whether the other line of a pair runs along the same place.
fn has_partner_near(net: &Net<'_>, path: &Path, over: &[Pt]) -> bool {
    let Some(partner) = net.partner else { return false };
    let (Some(a), Some(b)) = (over.first(), over.last()) else { return false };
    let middle = crate::picture::middle(*a, *b);
    let reach = f64::from(path.run.width) * 4.0 + 2.0 * f64::from(MM);
    partner.pieces.iter().any(|t| t.layer == path.around.layer && t.distance(middle) <= reach)
}
