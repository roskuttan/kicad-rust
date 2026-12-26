//! Why a track or a via is as it is: what it joins, why it goes that way, and why it is that wide.
//!
//! Nobody wrote down what was meant, so nothing here claims to know it. Each reason is worked out
//! from the board as it is, whoever or whatever made it, and what the board does not tell is said
//! as well.

use crate::around::Around;
use crate::copper::Copper;
use crate::flow::Web;
use crate::impedance::{Reason, WARMING};
use crate::picture::{Hole, Piece};
use crate::power::HOT;
use crate::route::{self, End};
use crate::run::{Run, lay, length, points, runs};
use crate::sheet::{between, distance_to_line};
use crate::signal::{Net, Path};
use crate::text::{number, size};
use crate::{Advisor, mm};
use ecad_board::{Board, Layer, NetId, Track, Via};
use ecad_geom::{MM, Nm, Pt, pt};
use ecad_guide::{Fix, Mark, Shape, Tip};
use ecad_intent::AmpsFrom;
use ecad_roles::{NetKind, PadRef};
use ecad_schematic::PinKind;
use ecad_sexpr::NodeId;
use ecad_signal::current::{Bar, PLATING};
use rayon::prelude::*;
use std::collections::{HashMap, HashSet};

/// What to think of a reason.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Verdict {
    /// It is so, neither good nor bad.
    Fact,
    Good,
    /// Something could be better.
    Flaw,
    /// The board does not tell enough to say it.
    Unknown,
}

#[derive(Clone, Debug)]
pub struct Because {
    pub verdict: Verdict,
    /// One or two short sentences.
    pub says: String,
    /// What it is about, besides the track itself.
    pub marks: Vec<Mark>,
    pub fix: Option<Fix>,
}

/// A track or a via of a board.
#[derive(Clone, Copy, Debug)]
pub enum Laid<'a> {
    Track(&'a Track),
    Via(&'a Via),
}

impl Laid<'_> {
    pub fn net(&self) -> NetId {
        match self {
            Laid::Track(t) => t.net,
            Laid::Via(v) => v.net,
        }
    }

    /// The middle of a track, or where a via is.
    pub fn at(&self) -> Pt {
        match self {
            Laid::Track(t) => t.mid.unwrap_or_else(|| between(t.start, t.end, 0.5)),
            Laid::Via(v) => v.position,
        }
    }

    pub fn node(&self) -> NodeId {
        match self {
            Laid::Track(t) => t.node,
            Laid::Via(v) => v.node,
        }
    }
}

/// What is to be thought of all tracks, vias and parts of a board.
#[derive(Clone, Debug, Default)]
pub struct Judgement {
    /// So many have only good reasons, or none that speaks against them.
    pub fine: usize,
    pub flawed: usize,
    /// So many can't be judged from the board alone.
    pub open: usize,
    /// Each flaw once, with a track, via or part that has it. Those of parts come first.
    pub flaws: Vec<Flaw>,
}

#[derive(Clone, Debug)]
pub struct Flaw {
    /// The first track or via that has it, or the part.
    pub node: NodeId,
    /// Its place on the board, if it is one of a part.
    pub part: Option<u32>,
    pub net: NetId,
    pub at: Pt,
    pub because: Because,
}

/// So many things are named one by one. Of more, only the number is said.
const NAMED: usize = 3;
/// A way may be this much longer than the shortest one and still count as short: a part of it, or
/// so many millimetres.
const DETOUR: (f64, f64) = (0.25, 2.0);
/// Shorter ends than this, in millimetres, lie in what they are joined to.
const STUB: f64 = 0.5;
/// Less current than this is none, in amperes.
const NOTHING: f64 = 1e-4;
/// A width is the same as another within so many nanometres.
const SAME: Nm = 5_000;

/// The current that each pad takes out of its net, in amperes, such as
/// `ecad_bench::Bench::at_pads` gives.
pub type Currents = HashMap<PadRef, f64>;

/// Knows all that is needed to answer for the copper of one net.
pub struct About<'a> {
    advisor: &'a Advisor,
    board: &'a Board,
    net: NetId,
    /// `None` if an area of the net was never filled.
    copper: Option<Copper>,
    /// The copper as it is joined on the board.
    web: Web,
    /// For each feed the current that each stretch of the copper has to carry.
    loads: Vec<(AmpsFrom, Vec<f64>)>,
    /// The current through each resistor of `web` with all parts at work, in amperes.
    flow: Option<Vec<f64>>,
    runs: Vec<Run>,
    tips: Vec<Tip>,
}

/// Whether a run could be on another layer, so that a via is not needed.
enum OtherWay {
    /// It could.
    Free(Because),
    /// Something is in the way there.
    Closed(Because),
    /// This part is on the one layer only.
    Bound(String),
    Unknown,
}

/// What falls apart if some copper is taken away.
struct Cut {
    /// The pads of each piece, the smallest first.
    sides: Vec<Vec<PadRef>>,
    /// Pieces that are only an area.
    areas: usize,
    /// It has an end that touches nothing.
    is_loose: bool,
}

pub(crate) fn fact(says: impl Into<String>) -> Because {
    Because { verdict: Verdict::Fact, says: says.into(), marks: Vec::new(), fix: None }
}

pub(crate) fn good(says: impl Into<String>) -> Because {
    Because { verdict: Verdict::Good, ..fact(says) }
}

pub(crate) fn flaw(says: impl Into<String>) -> Because {
    Because { verdict: Verdict::Flaw, ..fact(says) }
}

pub(crate) fn unknown(says: impl Into<String>) -> Because {
    Because { verdict: Verdict::Unknown, ..fact(says) }
}

/// `R1, C2 and C3`, or `R1, C2, C3 and 4 more`.
pub(crate) fn list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [all @ .., last] if names.len() <= NAMED => format!("{} and {last}", all.join(", ")),
        _ => format!("{} and {} more", names[..NAMED].join(", "), names.len() - NAMED),
    }
}

fn amount(amps: f64) -> String {
    match amps {
        a if a < 0.095 => format!("{} mA", number(a * 1000.0, 0)),
        a if a < 1.0 => format!("{} A", number(a, 2)),
        a => format!("{} A", number(a, 1)),
    }
}

/// The two shortest ways with corners of 45 degrees: the slanted part first, or last.
fn short_ways(a: Pt, b: Pt) -> [Vec<Pt>; 2] {
    let d = b - a;
    let slant = d.x.abs().min(d.y.abs());
    let slant = pt(slant * d.x.signum(), slant * d.y.signum());
    let way = |corner: Pt| {
        let mut all = vec![a, corner, b];
        all.dedup();
        all
    };
    [way(a + slant), way(b - slant)]
}

impl Advisor {
    /// Gets ready to answer for a net. `None` for copper without a net.
    pub fn about<'a>(
        &'a self,
        board: &'a Board,
        net: NetId,
        currents: Option<&Currents>,
    ) -> Option<About<'a>> {
        let tracks = self.picture.tracks.get(net.0 as usize).filter(|_| net != NetId::NONE)?;
        let mut copper = self.copper(board, net);
        let web = copper.as_ref().map(|c| c.web.clone()).unwrap_or_default();
        let flow = currents.zip(copper.as_ref()).and_then(|(c, copper)| self.flow(copper, net, c));
        let it = self.intent.net(net);
        let mut loads = Vec::new();
        for feed in &it.feeds {
            if let Some(load) = copper.as_mut().and_then(|c| self.load(c, net, feed, false)) {
                loads.push((feed.from.clone(), load.amps));
            }
        }
        let mut tips = Vec::new();
        if it.bus.is_fast() && !tracks.is_empty() {
            let vias = &self.picture.vias[net.0 as usize];
            self.signal(Net { net, tracks, vias, partner: self.partner(net) }, &mut tips);
        }
        tips.extend(self.noise_of(net, &[]));
        tips.extend(self.bare_of(net, tracks));
        tips.extend(self.supply(board, net).map(|t| t.1));
        let runs = runs(tracks);
        Some(About { advisor: self, board, net, copper, web, loads, flow, runs, tips })
    }

    /// The current through all copper of a net, if it is known at more than one of its pads.
    fn flow(&self, copper: &Copper, net: NetId, currents: &Currents) -> Option<Vec<f64>> {
        let pads = self.roles.nets[net.0 as usize].pads.iter();
        let takes = pads.filter_map(|r| Some((*copper.pads.get(r)?, *currents.get(r)?)));
        let takes: Vec<(u32, f64)> = takes.filter(|t| t.1 != 0.0).collect();
        // Where most comes in, or for ground where most goes out.
        let main = takes.iter().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))?;
        if takes.len() < 2 || main.1.abs() < NOTHING {
            return None;
        }
        let solver = copper.web.around(main.0);
        let mut amps = vec![0.0; solver.count()];
        for (node, takes) in &takes {
            if let Some(place) = solver.place(*node) {
                amps[place as usize] -= takes;
            }
        }
        let volts = solver.volts_with(amps, 0);
        let at = |node: u32| solver.place(node).map_or(0.0, |p| volts[p as usize]);
        Some(copper.web.bars.iter().map(|b| ((at(b.0) - at(b.1)) / b.2).abs()).collect())
    }

    /// `pin 5 of U4`, or only `R3` for parts with pins that are all the same.
    pub(crate) fn pin(&self, r: PadRef) -> String {
        let (part, pad) = (self.roles.part(r), self.roles.pad(r));
        if part.kind.is_passive() || part.pads.len() < 3 || pad.number.is_empty() {
            return part.reference.clone();
        }
        format!("pin {} of {}", pad.number, part.reference)
    }

    /// Whether power comes into a net at a pad.
    fn gives_power(&self, r: PadRef) -> bool {
        let pad = self.roles.pad(r);
        let is_out = pad.pin == Some(PinKind::PowerOut) && !self.roles.part(r).kind.is_passive();
        is_out || self.intent.net(pad.net).feeds.iter().any(|f| f.pads.contains(&r))
    }

    pub(crate) fn pins(&self, all: &[PadRef]) -> String {
        let mut names: Vec<String> = Vec::new();
        for name in all.iter().map(|&r| self.pin(r)) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        list(&names)
    }

    /// A net as people would call it. Names made up from a pin say little.
    pub(crate) fn called(&self, net: NetId) -> String {
        let name = self.name(net);
        let is_own = !name.starts_with("Net-(") && !name.starts_with("unconnected-(");
        let first = || self.roles.nets.get(net.0 as usize)?.pads.first();
        match first() {
            Some(&pad) if !is_own => format!("the track of {}", self.pin(pad)),
            _ => name,
        }
    }

    /// What a way would run into, in words.
    fn in_way(&self, way: &[Pt], layer: Layer, width: Nm, nets: &[NetId]) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        let mut last = Vec::new();
        for block in self.room.blocks(way, layer, width, nets) {
            use crate::room::Block;
            let (name, is_last) = match block {
                Block::Part(p) if self.roles.parts[p as usize].reference.is_empty() => {
                    ("a part without a name".to_owned(), true)
                }
                Block::Part(p) => (self.roles.parts[p as usize].reference.clone(), false),
                Block::Net(n) if n == NetId::NONE => ("copper without a net".to_owned(), true),
                Block::Net(n) => (self.called(n), false),
                Block::Edge => ("the edge of the board".to_owned(), true),
                Block::KeepOut => ("a keep-out area".to_owned(), true),
            };
            let to = if is_last { &mut last } else { &mut names };
            if !to.contains(&name) {
                to.push(name);
            }
        }
        names.extend(last);
        names
    }
}

impl Advisor {
    /// The reasons for some tracks and vias, net by net.
    pub fn reasons<'a>(
        &self,
        board: &Board,
        currents: Option<&Currents>,
        all: &[Laid<'a>],
        name: &(dyn Fn(Layer) -> String + Sync),
    ) -> Vec<(Laid<'a>, Vec<Because>)> {
        let mut nets: Vec<Vec<Laid>> = vec![Vec::new(); board.nets.len()];
        all.iter().for_each(|p| nets[p.net().0 as usize].push(*p));
        let of_net = |own: Vec<Laid<'a>>| {
            let about = own.first().and_then(|p| self.about(board, p.net(), currents));
            let because = |p| match (&about, p) {
                (None, _) => Vec::new(),
                (Some(a), Laid::Track(t)) => a.track(t.node, name),
                (Some(a), Laid::Via(v)) => a.via(v, name),
            };
            own.into_iter().map(|p| (p, because(p))).collect::<Vec<_>>()
        };
        nets.into_par_iter().flat_map_iter(of_net).collect()
    }

    /// Looks at all tracks, vias and parts. `watts` is what each part turns into heat.
    pub fn judge(
        &self,
        board: &Board,
        currents: Option<&Currents>,
        watts: Option<&[f64]>,
        name: &(dyn Fn(Layer) -> String + Sync),
    ) -> Judgement {
        let tracks = board.tracks.iter().map(Laid::Track);
        let every: Vec<Laid> = tracks.chain(board.vias.iter().map(Laid::Via)).collect();
        let mut out = Judgement::default();
        let parts = self.parts(board, watts);
        let of_parts = (0..board.footprints.len() as u32).into_par_iter();
        let of_parts: Vec<(u32, Vec<Because>)> = of_parts.map(|i| (i, parts.why(i))).collect();
        for (part, because) in of_parts.into_iter().filter(|p| !p.1.is_empty()) {
            out.count(&because);
            let f = &board.footprints[part as usize];
            let (node, at) = (f.node, f.transform.translate);
            for b in because.into_iter().filter(|b| b.verdict == Verdict::Flaw) {
                // A chip and its capacitor tell of the same thing.
                let is_same = |f: &Flaw| !b.marks.is_empty() && f.because.marks == b.marks;
                if out.flaws.iter().any(is_same) {
                    continue;
                }
                out.flaws.push(Flaw { node, part: Some(part), net: NetId::NONE, at, because: b });
            }
        }
        // The tracks of one way have the same flaws.
        let mut told = HashSet::new();
        for (piece, because) in self.reasons(board, currents, &every, name) {
            out.count(&because);
            for b in because.into_iter().filter(|b| b.verdict == Verdict::Flaw) {
                if told.insert((piece.net(), b.says.clone())) {
                    let (node, net, at) = (piece.node(), piece.net(), piece.at());
                    out.flaws.push(Flaw { node, part: None, net, at, because: b });
                }
            }
        }
        out
    }
}

impl Judgement {
    fn count(&mut self, because: &[Because]) {
        let has = |v: Verdict| because.iter().any(|b| b.verdict == v);
        match (has(Verdict::Flaw), has(Verdict::Unknown)) {
            (true, _) => self.flawed += 1,
            (_, true) => self.open += 1,
            _ => self.fine += 1,
        }
    }
}

impl About<'_> {
    /// Why a track is as it is. `name` gives the names of layers.
    pub fn track(&self, node: NodeId, name: &dyn Fn(Layer) -> String) -> Vec<Because> {
        let tracks = &self.advisor.picture.tracks[self.net.0 as usize];
        let Some(track) = tracks.iter().find(|t| t.node == node) else { return Vec::new() };
        let run = self.runs.iter().find(|r| r.tracks.contains(&node));
        let own = run.map_or(vec![node], |r| r.tracks.clone());
        let mut all = Vec::new();
        let bars = |own: &[NodeId]| -> Vec<usize> {
            let all = self.copper.iter().flat_map(|c| &c.stretches);
            all.filter(|s| own.contains(&s.track)).map(|s| s.number).collect()
        };
        let mut cut = self.cut(&bars(&own), STUB);
        if cut.as_ref().is_some_and(|c| c.is_loose) {
            // A part of it can still lead somewhere, by a via on its way.
            cut = self.cut(&bars(&[node]), 0.0);
        }
        all.push(match &cut {
            Some(cut) if cut.is_loose => {
                Because { fix: self.removal(&[node]), ..self.joins(cut) }
            },
            Some(cut) => self.joins(cut),
            None => unknown(format!(
                "An area of {} is not filled, so what this joins can't be told.",
                self.advisor.called(self.net)
            )),
        });
        let is_loose = cut.as_ref().is_some_and(|c| c.is_loose);
        if let Some(cut) = cut.filter(|_| !is_loose) {
            all.extend(self.way(&cut, track, name));
        }
        all.extend(self.width(track, run, name));
        all.extend(self.returns(run, name));
        all.extend(self.flaws(&own, tracks));
        all
    }

    /// Why a via is there.
    pub fn via(&self, via: &Via, name: &dyn Fn(Layer) -> String) -> Vec<Because> {
        let Some(hole) = self.advisor.picture.via(via) else { return Vec::new() };
        let gone = self.copper.iter().flat_map(|c| &c.vias);
        let gone: Vec<usize> = gone.filter(|v| v.0 == hole.at).map(|v| v.2).collect();
        let mut all = Vec::new();
        let here: Vec<&Run> = self.runs.iter().filter(|r| ends_at(r, hole.at)).collect();
        match self.cut(&gone, STUB) {
            Some(_) if self.touches(&gone) < 2 => {
                let says = "It leads nowhere: it joins copper on one layer only. It can go.";
                all.push(Because { fix: self.removal(&[via.node]), ..flaw(says) });
                return all;
            }
            Some(cut) if cut.sides.len() + cut.areas < 2 && self.is_dead_end(&gone) => {
                let says = "It leads nowhere: no pin is joined beyond it. It can go.";
                all.push(Because { fix: self.removal(&[via.node]), ..flaw(says) });
                return all;
            }
            Some(cut) if here.is_empty() => all.push(self.stitches(&hole, &cut)),
            Some(cut) => all.push(self.joins(&Cut { is_loose: false, ..cut })),
            None => {}
        }
        all.extend(self.changes(&hole, &here, name));
        all.extend(self.barrel(&hole));
        all.extend(self.flaws_at(hole.at));
        all
    }

    /// The nodes at the ends of some resistors, each once.
    fn ends(&self, bars: &[usize]) -> Vec<u32> {
        let ends = bars.iter().flat_map(|&i| [self.web.bars[i].0, self.web.bars[i].1]);
        let mut ends: Vec<u32> = ends.collect();
        ends.sort_unstable();
        ends.dedup();
        ends
    }

    /// At how many places some copper touches other copper of the net.
    fn touches(&self, gone: &[usize]) -> usize {
        let is_joined = self.web.joined_without(gone).is_joined();
        self.ends(gone).into_iter().filter(|&n| is_joined[n as usize]).count()
    }

    /// Whether some copper leads to pins and areas at one place at most.
    fn is_dead_end(&self, gone: &[usize]) -> bool {
        let left = self.web.joined_without(gone);
        self.ends(gone).into_iter().filter(|&n| !self.is_bare(&left, n)).count() < 2
    }

    /// Whether no pad and no area is joined to a node.
    fn is_bare(&self, web: &Web, node: u32) -> bool {
        let root = web.root(node);
        let Some(copper) = &self.copper else { return false };
        !copper.pads.values().chain(&copper.areas).any(|&n| web.root(n) == root)
    }

    /// What is left of the net without some of its copper. Ends up to `stub` millimetres long are
    /// not loose. `None` if areas are not filled.
    fn cut(&self, gone: &[usize], stub: f64) -> Option<Cut> {
        let copper = self.copper.as_ref()?;
        let left = self.web.joined_without(gone);
        // How often the copper that goes ends at each piece that stays.
        let mut ends: HashMap<u32, usize> = HashMap::new();
        for &i in gone {
            let bar = self.web.bars[i];
            for end in [bar.0, bar.1] {
                *ends.entry(left.root(end)).or_default() += 1;
            }
        }
        let mut sides: HashMap<u32, Vec<PadRef>> = ends.keys().map(|&e| (e, Vec::new())).collect();
        for &pad in &self.advisor.roles.nets[self.net.0 as usize].pads {
            let Some(&node) = copper.pads.get(&pad) else { continue };
            if let Some(side) = sides.get_mut(&left.root(node)) {
                side.push(pad);
            }
        }
        let areas: Vec<u32> = copper.areas.iter().map(|&a| left.root(a)).collect();
        let bare = || sides.iter().filter(|s| s.1.is_empty());
        let is_stub = |e: u32| {
            let own = copper.stretches.iter().filter(|s| gone.contains(&s.number));
            let mut own = own.filter(|s| s.length > stub);
            own.any(|s| {
                let bar = self.web.bars[s.number];
                left.root(bar.0) == e || left.root(bar.1) == e
            })
        };
        let is_loose = bare().any(|(&e, _)| ends[&e] == 1 && !areas.contains(&e) && is_stub(e));
        let areas = bare().filter(|(e, _)| areas.contains(e)).count();
        let mut sides: Vec<Vec<PadRef>> = sides.into_values().filter(|s| !s.is_empty()).collect();
        sides.sort_by_key(|s| (s.len(), s[0]));
        Some(Cut { sides, areas, is_loose })
    }

    fn joins(&self, cut: &Cut) -> Because {
        let a = self.advisor;
        let net = a.called(self.net);
        let kind = a.roles.kind(self.net);
        if cut.is_loose {
            return flaw("It leads nowhere: nothing is joined to its end. It can go.");
        }
        let (Some(near), sides) = (cut.sides.first(), cut.sides.len() + cut.areas) else {
            return fact("It joins no pins.");
        };
        if sides < 2 {
            return fact(match kind {
                NetKind::Signal => "All it joins is joined another way too, so it makes a ring.",
                _ => "All it joins is joined another way too, so the two share the current.",
            });
        }
        let rest: Vec<PadRef> = cut.sides[1..].iter().flatten().copied().collect();
        let gives = |r: &PadRef| a.gives_power(*r);
        fact(match kind {
            NetKind::Ground => {
                format!("It takes the current of {} back to {net}.", a.pins(near))
            }
            NetKind::Supply => {
                let (from, to) = if near.iter().any(gives) { (near, &rest) } else { (&rest, near) };
                let from: Vec<PadRef> = from.iter().copied().filter(gives).collect();
                match (from.is_empty(), to.is_empty()) {
                    (_, true) => format!("It joins {} to an area of {net}.", a.pins(near)),
                    (true, _) => format!("It brings {net} to {}.", a.pins(to)),
                    _ => format!("It brings {net} from {} to {}.", a.pins(&from), a.pins(to)),
                }
            }
            _ if rest.is_empty() => format!("It joins {} to an area of {net}.", a.pins(near)),
            _ => format!("It joins {} with {}.", a.pins(near), a.pins(&rest)),
        })
    }

    /// Why the signal does not go straight.
    fn way(
        &self,
        cut: &Cut,
        track: &Track,
        name: &dyn Fn(Layer) -> String,
    ) -> Option<Because> {
        let a = self.advisor;
        let i = self.net.0 as usize;
        if a.roles.kind(self.net) != NetKind::Signal || cut.sides.len() != 2 {
            return None;
        }
        let pads = &a.roles.nets[i].pads;
        let of = |side: &[PadRef]| -> Vec<&End> {
            let own = pads.iter().zip(&a.ends[i]).filter(|(p, _)| side.contains(p));
            own.map(|(_, e)| e).collect()
        };
        let web = route::Web::of(&a.picture.tracks[i], &a.ends[i]);
        let way = web.way(&of(&cut.sides[0]), &of(&cut.sides[1]))?;
        let (from, to) = (*way.points.first()?, *way.points.last()?);
        let short = short_ways(from, to);
        let least = length(&short[0]);
        let extra = way.length - least;
        let long = number(way.length, if way.length < 10.0 { 1 } else { 0 });
        if extra <= (DETOUR.0 * least).max(DETOUR.1) {
            return Some(good(format!("It goes the short way: {long} mm from pin to pin.")));
        }
        let extra = format!("{} mm longer than the shortest way", number(extra, 1));
        if let Some(partner) = a.intent.net(self.net).partner {
            let own = (a.picture.tracks[i].as_slice(), a.ends[i].as_slice());
            let j = partner.0 as usize;
            let other = (a.picture.tracks[j].as_slice(), a.ends[j].as_slice());
            let off = route::longer(&a.roles, own, other)?.abs();
            return (off < 1.0).then(|| {
                let partner = a.called(partner);
                let off = number(off, 2);
                good(format!("It is as long as {partner}, up to {off} mm, so both arrive together."))
            });
        }
        let on_both = |l: Layer| {
            let has = |p: Pt| a.ends[i].iter().any(|e| e.at == p && e.layers.contains(l));
            has(from) && has(to)
        };
        // On the layer of the track, or on one that both pins are on.
        let layers = a.picture.layers.iter().copied().filter(|&l| on_both(l));
        let layer = layers.clone().find(|&l| l == track.layer).or_else(|| layers.clone().next());
        let on = layer.unwrap_or(track.layer);
        let ways = short.map(|w| (a.in_way(&w, on, track.width, &[self.net]), w));
        let (blocks, short) = ways.into_iter().min_by_key(|w| w.0.len())?;
        let mark = Mark::line(short).on(on);
        if blocks.is_empty() {
            let says = format!("It is {extra}, which is free on {}.", name(on));
            let fix = self.straightened(track, layer?, &mark);
            return Some(Because { marks: vec![mark], fix, ..flaw(says) });
        }
        let verb = if blocks.len() == 1 && !blocks[0].contains(" and ") { "is" } else { "are" };
        let says = format!("It is {extra}: {} {verb} in between.", list(&blocks));
        Some(Because { marks: vec![mark], ..fact(says) })
    }

    fn width(
        &self,
        track: &Track,
        run: Option<&Run>,
        name: &dyn Fn(Layer) -> String,
    ) -> Option<Because> {
        let a = self.advisor;
        let it = a.intent.net(self.net);
        let bar = a.bar(track);
        let wide = size(track.width);
        let bears = amount(bar.amps_for(WARMING));
        if let Some(ruled) = a.ruled.get(&(self.net, track.layer)) {
            let rule = &ruled.name;
            return Some(match ruled.width.clamp(track.width) == track.width {
                true => good(format!("The rule {rule} asks for this width.")),
                false => flaw(format!("The rule {rule} asks for another width.")),
            });
        }
        if it.kind != NetKind::Signal {
            return Some(self.for_current(track, &bar, &bears));
        }
        if let (Some(wanted), Some(run)) = (&it.ohms, run) {
            return self.for_ohms(track, run, wanted.ohms, name);
        }
        let class = a.room.sizes(self.net).width;
        if track.width < class - SAME {
            let piece = Piece {
                net: self.net,
                layer: 0,
                a: track.start,
                b: track.end,
                width: class,
            };
            let has_room = a.room.takes_width(&piece, track.layer, class, &[self.net]);
            let class = size(class);
            return Some(match has_room {
                false => good(format!("It is thinner than the usual {class}: no room for more here.")),
                true => fact(format!("It is thinner than the usual {class}, but {wide} bears {bears}.")),
            });
        }
        let is_class = (track.width - class).abs() <= SAME;
        let from = if is_class { ", the usual width of this board" } else { "" };
        Some(good(format!("{wide}{from}, bears {bears}. A signal needs far less.")))
    }

    /// The width of a supply or of ground.
    fn for_current(&self, track: &Track, bar: &Bar, bears: &str) -> Because {
        let a = self.advisor;
        let net = a.called(self.net);
        let own = || {
            let all = self.copper.iter().flat_map(|c| c.stretches.iter().enumerate());
            all.filter(|(_, s)| s.track == track.node)
        };
        if let Some(flow) = &self.flow {
            let amps = own().map(|(_, s)| flow[s.number]).fold(0.0, f64::max);
            let warming = bar.warming(amps);
            let least = (bar.width_for(amps, WARMING) * 20.0).ceil() / 20.0;
            let says = match amps {
                a if a < NOTHING => format!("Hardly any current flows here, and it bears {bears}."),
                _ => format!("About {} flow here at most, and it bears {bears}.", amount(amps)),
            };
            return match warming {
                w if w <= WARMING => good(says),
                w => {
                    let warm = number(w, 0);
                    let least = size((least * f64::from(MM)) as Nm);
                    let says = format!(
                        "About {} flow here at most, which warms it by {warm} °C. {least} is right.",
                        amount(amps)
                    );
                    if w <= HOT { fact(says) } else { flaw(says) }
                }
            };
        }
        let bears = format!("{} bears {bears}, {} °C warmer then", size(track.width), WARMING);
        // The current here, and what gives it.
        let mut most: Option<(f64, f64, &AmpsFrom)> = None;
        for (from, amps) in &self.loads {
            for (i, s) in own() {
                let amps = amps[i];
                let warming = s.bar.warming(amps);
                if most.as_ref().is_none_or(|m| amps > m.0) {
                    most = Some((amps, warming, from));
                }
            }
        }
        let Some((amps, warming, from)) = most.filter(|m| m.0 > 1e-3) else {
            let who = if a.roles.kind(self.net) == NetKind::Ground { "comes back" } else { "flows" };
            return unknown(format!("{bears}. How much {who} here, the board doesn't tell."));
        };
        let who = match from {
            AmpsFrom::Fuse(f) => format!("{} lets up to {} through", a.part(*f), amount(amps)),
            AmpsFrom::Regulator(r) => format!("{} gives up to {}", a.part(*r), amount(amps)),
            AmpsFrom::Told => format!("{net} carries up to {}", amount(amps)),
        };
        let least = (bar.width_for(amps, WARMING) * 20.0).ceil() / 20.0;
        let least = size((least * f64::from(MM)) as Nm);
        let warm = number(warming, if warming < 1.0 { 1 } else { 0 });
        let says = format!("{who}, which warms {} by {warm} °C.", size(track.width));
        match warming {
            w if w <= WARMING => good(format!("{says} {least} would do.")),
            w if w <= HOT => fact(format!("{says} That is bearable, {least} is better.")),
            _ => flaw(format!("{says} It should be {least}.")),
        }
    }

    /// The width of a track that has to have an impedance.
    fn for_ohms(
        &self,
        track: &Track,
        run: &Run,
        wanted: ecad_intent::Ohms,
        name: &dyn Fn(Layer) -> String,
    ) -> Option<Because> {
        let a = self.advisor;
        let bus = a.needs(self.net).name;
        let wants = format!("{} wants {} Ω", crate::text::capital(bus), number(wanted.ohms, 0));
        if a.guesses_stack() {
            return Some(unknown(format!(
                "{wants}, which comes from width and layers. Fill in the layer stack to check it."
            )));
        }
        let tracks = &a.picture.tracks[self.net.0 as usize];
        let vias = &a.picture.vias[self.net.0 as usize];
        let net = Net { net: self.net, tracks, vias, partner: a.partner(self.net) };
        let around = Around::of(&a.picture, &a.lines.stack, run)?;
        let over = around.main().map(|p| (name(a.picture.layers[p.layer]), p.height));
        let path = Path { run: run.clone(), around };
        let steps = a.steps(&net, std::slice::from_ref(&path), wanted.ohms)?;
        let whole: f64 = steps.iter().map(|s| s.length).sum();
        let ohms = steps.iter().map(|s| s.length * s.ohms).sum::<f64>() / whole.max(1e-9);
        let over = over.map_or(String::new(), |(layer, height)| {
            format!(" and {} mm to {layer}", number(height, 2))
        });
        let has = format!("{wants}. {} wide{over} gives {}", size(track.width), number(ohms, 0));
        if (wanted.from..=wanted.to).contains(&ohms) {
            return Some(good(format!("{has}.")));
        }
        let right = a.sizes(self.net, track.layer);
        let right = match (&right.reason, right.gap) {
            (Reason::Ohms { .. }, Some(gap)) => {
                format!(". {} wide, {} apart is right.", size(right.width), size(gap))
            }
            (Reason::Ohms { .. }, None) => format!(". {} is right.", size(right.width)),
            _ => ".".to_owned(),
        };
        // Short stretches at pins hardly count.
        let is_short = whole < a.needs(self.net).edge / (2.0 * crate::signal::DELAY) / 5.0;
        Some(match is_short {
            true => fact(format!("{has}. That hardly counts on {} mm.", number(whole, 1))),
            false => flaw(format!("{has}{right}")),
        })
    }

    /// Where the current of a fast signal comes back.
    fn returns(&self, run: Option<&Run>, name: &dyn Fn(Layer) -> String) -> Option<Because> {
        let a = self.advisor;
        if !a.intent.net(self.net).bus.is_fast() {
            return None;
        }
        let around = Around::of(&a.picture, &a.lines.stack, run?)?;
        let plane = around.main().filter(|p| p.gaps.is_empty())?;
        let net = a.picture.sheets[plane.layer].net_at(run?.points[0])?;
        let (net, layer) = (a.called(net), name(a.picture.layers[plane.layer]));
        Some(good(format!(
            "It is fast, and {net} on {layer} lies along all of it, so its current comes back close by."
        )))
    }

    /// What the advice says about tracks. The width is told already.
    fn flaws(&self, own: &[NodeId], tracks: &[Track]) -> Vec<Because> {
        let own: Vec<&Track> = tracks.iter().filter(|t| own.contains(&t.node)).collect();
        let is_on = |m: &Mark| {
            let Shape::Line(line) = &m.shape else { return false };
            let near = |t: &&Track, p: Pt| {
                let way = points(t);
                let mut legs = way.windows(2);
                legs.any(|w| distance_to_line(p, w[0], w[1]) <= f64::from(t.width))
            };
            let mut on = own.iter().filter(|t| m.layer == Some(t.layer));
            on.any(|t| line.iter().any(|&p| near(t, p)))
        };
        let told = ["thin-supply", "impedance"];
        let about = |t: &&Tip| {
            !told.contains(&t.key)
                && (own.iter().any(|o| t.nodes.contains(&o.node)) || t.marks.iter().any(is_on))
        };
        self.tips.iter().filter(about).map(tell).collect()
    }

    fn flaws_at(&self, at: Pt) -> Vec<Because> {
        let is_here = |m: &Mark| match &m.shape {
            Shape::Point(p) => *p == at,
            Shape::Line(line) => line.first() == Some(&at),
            Shape::Area(_) => false,
        };
        let here = self.tips.iter().filter(|t| t.at == Some(at) || t.marks.iter().any(is_here));
        here.filter(|t| t.key == "return-via").map(tell).collect()
    }

    /// About a via that no track leads to.
    fn stitches(&self, hole: &Hole, cut: &Cut) -> Because {
        let a = self.advisor;
        let net = a.called(self.net);
        let under = self.board.footprints.iter().zip(&a.roles.parts).find(|(f, _)| {
            f.pads.iter().any(|p| {
                let size = p.stack.on(Layer::F_CU).size;
                let is_large = size.x.min(size.y) > 2 * hole.drill;
                let half = pt(size.x / 2, size.y / 2);
                let d = (hole.at - p.position).rotated(-p.angle);
                p.net == self.net && is_large && d.x.abs() <= half.x && d.y.abs() <= half.y
            })
        });
        if let Some((_, part)) = under {
            return good(format!(
                "It leads current and warmth of {} down to {net} on other layers.",
                part.reference
            ));
        }
        if cut.sides.len() + cut.areas >= 2 {
            return good(format!("It joins two areas of {net} that would be apart without it."));
        }
        good(format!("It joins the areas of {net}, so that currents change layers close by."))
    }

    /// Why a signal changes its layer at a hole.
    fn changes(
        &self,
        hole: &Hole,
        here: &[&Run],
        name: &dyn Fn(Layer) -> String,
    ) -> Option<Because> {
        let a = self.advisor;
        let layers = &a.picture.layers;
        // The longest first.
        let mut on: Vec<(Layer, &Run)> = here.iter().map(|r| (r.layer, *r)).collect();
        on.sort_by(|a, b| b.1.length.total_cmp(&a.1.length));
        let (main, _) = *on.first()?;
        let Some((other, run)) = on.iter().copied().find(|r| r.0 != main) else {
            // From a track down into an area.
            let areas = layers.iter().zip(&a.picture.sheets).filter(|(l, _)| **l != main);
            let mut into = areas.filter(|(_, s)| s.net_at(hole.at) == Some(self.net));
            let (layer, _) = into.next()?;
            let net = a.called(self.net);
            let to = name(*layer);
            return Some(good(format!("It goes down to the area of {net} on {to}, the short way.")));
        };
        let (one, two) = (self.other_way(hole, run, main, &on, name), {
            let back = on.iter().find(|r| r.0 == main)?.1;
            self.other_way(hole, back, other, &on, name)
        });
        Some(match (one, two) {
            (OtherWay::Free(b), _) | (_, OtherWay::Free(b)) => b,
            (OtherWay::Closed(b), _) | (_, OtherWay::Closed(b)) => b,
            (OtherWay::Bound(a), OtherWay::Bound(b)) => {
                let (from, to) = (name(main), name(other));
                good(format!("It leads from {b} on {from} to {a} on {to}."))
            }
            (OtherWay::Bound(part), _) => {
                good(format!("It changes to {}, because {part} is there.", name(other)))
            }
            (_, OtherWay::Bound(part)) => {
                good(format!("It changes to {}, because {part} is there.", name(main)))
            }
            _ => return None,
        })
    }

    /// Whether a run could be on the layer that a via at its end comes from. `on` are all runs
    /// that end there.
    fn other_way(
        &self,
        hole: &Hole,
        run: &Run,
        to: Layer,
        on: &[(Layer, &Run)],
        name: &dyn Fn(Layer) -> String,
    ) -> OtherWay {
        let a = self.advisor;
        let from = run.layer;
        let ends = [run.points[0], run.points[run.points.len() - 1]];
        let far = if ends[0] == hole.at { ends[1] } else { ends[0] };
        let is_near = |p: Pt, reach: Nm| {
            let mut legs = run.points.windows(2);
            legs.any(|w| distance_to_line(p, w[0], w[1]) <= f64::from(reach))
        };
        let pads = &a.ends[self.net.0 as usize];
        let is_bound = |e: &&End| is_near(e.at, e.reach + run.width / 2) && !e.layers.contains(to);
        if let Some(pad) = pads.iter().find(is_bound) {
            return OtherWay::Bound(a.roles.parts[pad.part as usize].reference.clone());
        }
        let marks = vec![Mark::line(run.points.clone()).on(from)];
        let blocks = a.in_way(&run.points, to, run.width, &[self.net]);
        let (here, there) = (name(from), name(to));
        if !blocks.is_empty() {
            let verb = if blocks.len() == 1 { "is" } else { "are" };
            let blocks = list(&blocks);
            let says = format!("It changes to {here}, as {blocks} {verb} in the way on {there}.");
            return OtherWay::Closed(Because { marks, ..good(says) });
        }
        let (Some(place), Some(own)) = (a.picture.place(to), a.picture.place(from)) else {
            return OtherWay::Unknown;
        };
        let under = |w: &[Pt]| a.picture.sheets[place].net_at(between(w[0], w[1], 0.5));
        let mut areas = run.points.windows(2).filter_map(under);
        if let Some(cut) = areas.find(|&n| n != self.net) {
            let cut = a.called(cut);
            let says =
                format!("It changes to {here}, so it does not cut the area of {cut} on {there}.");
            return OtherWay::Closed(Because { marks, ..good(says) });
        }
        // Areas and other tracks may need the via too.
        let has_area = a.picture.sheets.iter().any(|s| s.net_at(hole.at) == Some(self.net));
        let is_plane = a.picture.is_plane[place] || a.picture.is_plane[own];
        let is_along = |r: &Run| {
            let ends = [r.points[0], r.points[r.points.len() - 1]];
            r.layer == from && r.tracks != run.tracks && ends.iter().any(|&p| is_near(p, run.width))
        };
        // A line that has to have an impedance or a partner is meant for its layer, and so is a
        // width that a rule asks for.
        let it = a.intent.net(self.net);
        let is_right = a.ruled.get(&(self.net, to));
        let is_right = is_right.is_none_or(|r| r.width.clamp(run.width) == run.width);
        let is_meant = it.ohms.is_some() || it.partner.is_some() || !is_right;
        let is_shared = has_area || is_plane || on.len() > 2;
        if is_meant || is_shared || self.runs.iter().any(is_along) {
            return OtherWay::Unknown;
        }
        // What is at the other end has to be reached from there as well.
        let is_hole = a.picture.holes.all.iter().any(|h| {
            h.net == self.net && h.at == far && h.first <= place && place <= h.last
        });
        let is_pad = pads.iter().any(|e| mm(e.at, far) * f64::from(MM) <= f64::from(e.reach));
        if !is_hole && !is_pad {
            return OtherWay::Unknown;
        }
        let long = number(run.length, 1);
        let says = format!("The {long} mm on {here} would fit on {there} too, without this via.");
        let mut fix = self.moved(run, to, [hole.at, far]);
        if let Some(fix) = &mut fix {
            fix.label = format!("Move it to {there}");
            fix.ghost = vec![Mark::line(run.points.clone()).on(to)];
        }
        OtherWay::Free(Because { marks, fix, ..flaw(says) })
    }

    /// Whether the person said that some copper has to stay as it is.
    fn is_locked(&self, nodes: &[NodeId]) -> bool {
        let tracks = self.board.tracks.iter().filter(|t| t.locked).map(|t| t.node);
        let mut all = tracks.chain(self.board.vias.iter().filter(|v| v.locked).map(|v| v.node));
        all.any(|n| nodes.contains(&n))
    }

    /// Takes copper away that joins nothing, with all that leads only there.
    fn removal(&self, nodes: &[NodeId]) -> Option<Fix> {
        let copper = self.copper.as_ref()?;
        let vias = self.board.vias.iter().filter(|v| v.net == self.net);
        let vias: Vec<(NodeId, Pt)> = vias.map(|v| (v.node, v.position)).collect();
        // Each piece with its resistors, and for tracks where they start.
        let tracks = self.advisor.picture.tracks[self.net.0 as usize].iter();
        let tracks = tracks.zip(&copper.starts).map(|(t, &start)| {
            let own = copper.stretches.iter().filter(|s| s.track == t.node);
            (t.node, own.map(|s| s.number).collect::<Vec<usize>>(), Some(start))
        });
        let holes = vias.into_iter().map(|(node, at)| {
            let own = copper.vias.iter().filter(|v| v.0 == at);
            (node, own.map(|v| v.2).collect(), None)
        });
        let (mut gone, mut left): (Vec<_>, Vec<_>) =
            tracks.chain(holes).partition(|p| nodes.contains(&p.0));
        loop {
            let bars: Vec<usize> = gone.iter().flat_map(|p| p.1.iter().copied()).collect();
            let touched: HashSet<u32> = self.ends(&bars).iter().map(|&e| self.web.root(e)).collect();
            let is_dead = |p: &(NodeId, Vec<usize>, Option<u32>)| {
                let own: Vec<u32> = self.ends(&p.1).into_iter().chain(p.2).collect();
                if !own.iter().any(|&e| touched.contains(&self.web.root(e))) {
                    return false;
                }
                let is_short = |&i: &usize| {
                    let bar = self.web.bars[i];
                    self.web.root(bar.0) == self.web.root(bar.1)
                };
                // It is of use as long as it joins two things, or lies in something of use.
                let least = if p.1.iter().all(is_short) { 1 } else { 2 };
                let without = self.web.joined_without(&[&bars[..], &p.1].concat());
                let is_used = |e: &&u32| !self.is_bare(&without, **e);
                let used = own.iter().filter(is_used).map(|&e| self.web.root(e));
                used.collect::<HashSet<u32>>().len() < least
            };
            let Some(i) = left.iter().position(is_dead) else { break };
            gone.push(left.swap_remove(i));
        }
        let nodes: Vec<NodeId> = gone.into_iter().map(|p| p.0).collect();
        (!self.is_locked(&nodes)).then(|| Fix::board("Take it away", move |e| e.delete(&nodes)))
    }

    /// Lays the only connection of a net along the line that is marked.
    fn straightened(&self, track: &Track, layer: Layer, way: &Mark) -> Option<Fix> {
        let a = self.advisor;
        let pads = &a.roles.nets[self.net.0 as usize].pads;
        let has_zone = self.board.zones.iter().any(|z| z.net == self.net);
        let tracks = self.board.tracks.iter().filter(|t| t.net == self.net).map(|t| t.node);
        let vias = self.board.vias.iter().filter(|v| v.net == self.net).map(|v| v.node);
        let old: Vec<NodeId> = tracks.chain(vias).collect();
        let Shape::Line(line) = &way.shape else { return None };
        if pads.len() != 2 || has_zone || self.is_locked(&old) {
            return None;
        }
        let (line, width) = (line.clone(), track.width);
        let net = a.names[self.net.0 as usize].clone();
        let change = move |e: &mut ecad_board::Edit| {
            e.delete(&old)?;
            for leg in line.windows(2) {
                lay(e, [leg[0], leg[1]], width, layer, &net)?;
            }
            Ok(())
        };
        Some(Fix::board("Lay it the short way", change).with_ghost(vec![way.clone()]))
    }

    /// Takes a run to another layer, without the vias at its ends that are of no use then.
    fn moved(&self, run: &Run, to: Layer, ends: [Pt; 2]) -> Option<Fix> {
        let is_needed = |at: Pt| {
            let has_area =
                self.advisor.picture.sheets.iter().any(|s| s.net_at(at) == Some(self.net));
            let is_other = |r: &Run| r.layer != to && r.tracks != run.tracks;
            let mut others = self.runs.iter().filter(|r| is_other(r));
            let touches = |r: &Run| {
                let mut legs = r.points.windows(2);
                legs.any(|w| distance_to_line(at, w[0], w[1]) <= f64::from(r.width))
            };
            let mut pads = self.advisor.ends[self.net.0 as usize].iter();
            let is_apart = |e: &End| {
                let is_at = mm(e.at, at) * f64::from(MM) <= f64::from(e.reach);
                is_at && !e.layers.contains(to)
            };
            has_area || others.any(touches) || pads.any(is_apart)
        };
        let own = self.board.vias.iter().filter(|v| v.net == self.net);
        let gone = own.filter(|v| ends.contains(&v.position) && !is_needed(v.position));
        let gone: Vec<NodeId> = gone.map(|v| v.node).collect();
        let tracks = run.tracks.clone();
        if gone.is_empty() || self.is_locked(&gone) || self.is_locked(&tracks) {
            return None;
        }
        Some(Fix::board("", move |e| {
            tracks.iter().try_for_each(|&t| e.set_layer(t, to))?;
            e.delete(&gone)
        }))
    }

    /// How much current a via bears, where that matters.
    fn barrel(&self, hole: &Hole) -> Option<Because> {
        if self.advisor.roles.kind(self.net) == NetKind::Signal {
            return None;
        }
        let copper = self.copper.as_ref()?;
        let (_, barrel, _) = copper.vias.iter().find(|v| v.0 == hole.at)?;
        if barrel.area() <= 0.0 {
            return None;
        }
        let bears = amount(barrel.amps_for(WARMING));
        if let Some(flow) = &self.flow {
            let own = copper.vias.iter().filter(|v| v.0 == hole.at).map(|v| flow[v.2]);
            let amps = own.fold(0.0, f64::max);
            let says = match amps {
                a if a < NOTHING => format!("Hardly any current flows here, and it bears {bears}."),
                _ => format!("About {} flow here at most, and it bears {bears}.", amount(amps)),
            };
            let is_fine = amps <= barrel.amps_for(HOT);
            return Some(if is_fine { good(says) } else { flaw(says) });
        }
        let plating = number(PLATING * 1000.0, 0);
        Some(fact(format!("It bears {bears} with the usual {plating} µm of copper on its wall.")))
    }
}

/// Whether a run ends at a place.
fn ends_at(run: &Run, at: Pt) -> bool {
    run.points.first() == Some(&at) || run.points.last() == Some(&at)
}

fn tell(tip: &Tip) -> Because {
    Because { marks: tip.marks.clone(), fix: tip.fix.clone(), ..flaw(format!("{}.", tip.title)) }
}
