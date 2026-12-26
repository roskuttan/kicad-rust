//! Why a part is where it is: what it serves there, whether that works from there, how warm it
//! gets by others, and whether the edge of the board is where it needs it.
//!
//! As with tracks, nothing here claims to know what was meant. A distance is only called good or bad
//! where there is a measure for it, and otherwise it is just said.

use crate::crystal;
use crate::sheet::{between, distance_to_line};
use crate::shift::Shift;
use crate::supply::{FAR, FAR_FOR_SWITCHING, Nearest, Rail};
use crate::text::{capital, count, number};
use crate::why::{Because, fact, flaw, good, list, unknown};
use crate::{Advisor, mm};
use ecad_arrange::edge::{direction, facing};
use ecad_arrange::heat::{Spread, minds};
use ecad_board::{Board, NetId};
use ecad_geom::{MM, Pt, pt};
use ecad_guide::{Fix, Mark};
use ecad_poly::{PolySet, edges};
use ecad_roles::{Bond, BondKind, Kind, NetKind, PadRef};
use std::collections::HashMap;

/// Capacitors from here on hold energy for a whole supply, wherever they are on it.
const LARGE: f64 = 3.9e-6;
/// So far, in millimetres, helpers of a pin are on most finished boards.
const CLOSE: f64 = 10.0;
/// Parts at a pin that listens to a weak signal are at most 4 mm away on boards of the last years.
const WEAK: f64 = 5.0;
/// An opening is at the edge if it is no further inside or outside than this, in millimetres.
const INSIDE: f64 = 3.0;
const OUTSIDE: f64 = 10.0;
/// Pins this near to the edge can be reached with a cable or a finger, in millimetres.
const REACHED: f64 = 6.0;
/// Only if a chip is so much closer to a connector than its protection, in millimetres, a surge gets
/// there first.
const AHEAD: f64 = 3.0;
/// So many degrees more cost an electrolytic capacitor half of its life.
const WARM: f64 = 10.0;
/// So many make a sensor wrong.
const WRONG: f64 = 2.0;
/// Less than this is nothing to speak of, in degrees and in watts.
const COOL: f64 = 0.5;
const LITTLE: f64 = 0.1;
/// Turning a part round has to save this much, in millimetres and as a part of what there is.
const SAVES: (f64, f64) = (1.5, 0.25);

/// Knows all that is needed to answer for the places of parts.
pub struct Parts<'a> {
    advisor: &'a Advisor,
    board: &'a Board,
    rails: Vec<Rail>,
    outline: PolySet,
    /// What each part turns into heat, if that is known.
    watts: Option<&'a [f64]>,
    spread: Spread,
}

impl Advisor {
    /// Gets ready to answer for parts. `watts` is what each of them turns into heat, such as a
    /// `ecad_bench::State` has it.
    pub fn parts<'a>(&'a self, board: &'a Board, watts: Option<&'a [f64]>) -> Parts<'a> {
        Parts {
            advisor: self,
            board,
            rails: self.rails(board, &|r| at(board, r)),
            outline: ecad_shape::closed::board_area(board, 5000).area,
            watts,
            spread: Spread::of(board),
        }
    }
}

fn at(board: &Board, r: PadRef) -> Pt {
    board.footprints[r.part as usize].pads[r.pad as usize].position
}

/// `0.8 mm`, or `23 mm`.
fn long(away: f64) -> String {
    format!("{} mm", number(away, if away < 9.95 { 1 } else { 0 }))
}

impl Parts<'_> {
    fn at(&self, r: PadRef) -> Pt {
        at(self.board, r)
    }

    fn name(&self, part: u32) -> &str {
        &self.advisor.roles.parts[part as usize].reference
    }

    fn away(&self, a: PadRef, b: PadRef) -> f64 {
        mm(self.at(a), self.at(b))
    }

    fn line(&self, a: PadRef, b: PadRef) -> Vec<Mark> {
        vec![Mark::line(vec![self.at(a), self.at(b)])]
    }

    /// The reasons for the place of a part, which is given by its place on the board.
    pub fn why(&self, part: u32) -> Vec<Because> {
        let own = &self.advisor.roles.parts[part as usize];
        let is_mechanical = matches!(own.kind, Kind::MountingHole | Kind::Fiducial | Kind::Graphic);
        if is_mechanical || own.pads.is_empty() {
            return Vec::new();
        }
        if self.outline.rings().next().is_none() {
            return vec![unknown("The board has no edge yet, so no place on it can be judged.")];
        }
        let mut pads = self.board.footprints[part as usize].pads.iter();
        if !pads.any(|p| self.advisor.room.is_inside(p.position)) {
            return vec![unknown("It is not on the board yet, so its place has no reason.")];
        }
        let mut all: Vec<Because> = self.edge(part).into_iter().collect();
        all.extend(self.steadies(part));
        all.extend(self.serves(part));
        all.extend(self.lives(part));
        all.extend(self.warmth(part));
        if all.is_empty() {
            all.extend(self.neighbour(part));
        }
        all.extend(self.turned(part));
        all.extend(self.helpers(part));
        if all.is_empty() {
            all.push(unknown("Nothing on the board tells why it is just here."));
        }
        all
    }

    /// Whether an opening or an antenna is at the edge of the board.
    fn edge(&self, part: u32) -> Option<Because> {
        let kind = self.advisor.roles.parts[part as usize].kind;
        let f = &self.board.footprints[part as usize];
        let is_radio = kind.is_chip();
        if !is_radio && !matches!(kind, Kind::Connector | Kind::Switch) {
            return None;
        }
        let Some(front) = facing(f, kind) else {
            let far = f.pads.iter().map(|p| self.beside_edge(p.position)).min_by(f64::total_cmp)?;
            let says = format!("{} from the edge, so it can be reached.", capital(&long(far)));
            return (!is_radio && far <= REACHED).then(|| good(says));
        };
        let d = direction(front.quarter);
        let pads = f.pads.iter().map(|p| f.transform.invert(p.position));
        let middle = |on: fn(Pt) -> i32| {
            let all: Vec<i64> = pads.clone().map(|p| i64::from(on(p))).collect();
            (all.iter().sum::<i64>() / all.len().max(1) as i64) as i32
        };
        let from = match d.x {
            0 => pt(middle(|p| p.x), d.y * front.at),
            _ => pt(d.x * front.at, middle(|p| p.y)),
        };
        let from = f.transform.apply(from);
        let ahead = f.transform.apply(pt(d.x * MM, d.y * MM)) - f.transform.apply(pt(0, 0));
        let far = self.to_edge(from, ahead)?;
        let is_there = (-OUTSIDE..=INSIDE).contains(&far);
        Some(match (is_radio, is_there) {
            (false, true) => good("At the edge, with its opening outwards, so it can be reached."),
            (true, true) => good("At the edge, with its antenna away from the copper."),
            (false, false) if far > 0.0 => unknown(format!(
                "Its opening is {} from the edge it points to. The board doesn't tell whether a \
                 plug still gets there.",
                long(far)
            )),
            (true, false) if far > 0.0 => unknown(format!(
                "Its antenna is {} from the edge it points to. It reaches farthest with nothing \
                 but air in front.",
                long(far)
            )),
            _ => return None,
        })
    }

    /// How far a place is from the edge of the board, in millimetres.
    fn beside_edge(&self, p: Pt) -> f64 {
        let segments = self.outline.rings().flat_map(|r| edges(r));
        let far = segments.map(|s| distance_to_line(p, s.a, s.b) / f64::from(MM));
        far.min_by(f64::total_cmp).unwrap_or(f64::INFINITY)
    }

    /// How far it is to the edge of the board in a direction, in millimetres. Less than 0 if the
    /// edge is behind.
    fn to_edge(&self, from: Pt, ahead: Pt) -> Option<f64> {
        let (dx, dy) = (f64::from(ahead.x), f64::from(ahead.y));
        let hit = |a: Pt, b: Pt| {
            let (ax, ay) = (f64::from(a.x) - f64::from(from.x), f64::from(a.y) - f64::from(from.y));
            let (ex, ey) = (f64::from(b.x) - f64::from(a.x), f64::from(b.y) - f64::from(a.y));
            let across = dx * ey - dy * ex;
            if across == 0.0 {
                return None;
            }
            let along = (ax * dy - ay * dx) / across;
            // `ahead` is one millimetre long.
            (0.0..=1.0).contains(&along).then(|| (ax * ey - ay * ex) / across)
        };
        let segments = self.outline.rings().flat_map(|r| edges(r));
        let all = segments.filter_map(|s| hit(s.a, s.b));
        match self.advisor.room.is_inside(from) {
            true => all.filter(|t| *t >= 0.0).min_by(f64::total_cmp),
            false => all.filter(|t| *t <= 0.0).max_by(f64::total_cmp),
        }
    }

    /// What a capacitor between a supply and ground does from where it is.
    fn steadies(&self, part: u32) -> Vec<Because> {
        let a = self.advisor;
        let own = &a.roles.parts[part as usize];
        let Some(ground) = a.ground_pad(part) else { return Vec::new() };
        let pad = PadRef { part, pad: 1 - ground.pad };
        let net = a.roles.pad(pad).net;
        if a.roles.kind(net) != NetKind::Supply {
            return Vec::new();
        }
        let supply = a.name(net);
        // The chips that have nothing nearer.
        let mine = self.rails.iter().filter_map(|r| {
            let near = r.nearest.as_ref().filter(|n| n.pad.part == part)?;
            Some((r, near))
        });
        let mut mine: Vec<(&Rail, &Nearest)> = mine.collect();
        mine.sort_by(|a, b| a.1.excess(a.0.is_switching).total_cmp(&b.1.excess(b.0.is_switching)));
        if let Some((first, near)) = mine.first().copied() {
            if !near.is_far(first.is_switching) {
                return vec![self.close(first, near, &supply)];
            }
            return vec![self.far(first, near, true)];
        }
        // Somebody else is nearer there.
        let chips = a.roles.nets[net.0 as usize].pads.iter().copied();
        let chips = chips.filter(|r| a.roles.part(*r).kind.is_chip());
        let near = chips.min_by(|x, y| self.away(pad, *x).total_cmp(&self.away(pad, *y)));
        let is_large = own.value.is_some_and(|v| v >= LARGE);
        let Some(pin) = near else {
            let says = format!("It holds energy for {supply}. No chip here takes power from it.");
            return if is_large { vec![fact(says)] } else { Vec::new() };
        };
        let (away, to) = (self.away(pad, pin), a.pin(pin));
        let nano = a.loop_through(net, [self.at(pin), self.at(pad)], self.away(pad, ground));
        let one = if is_large {
            good(format!(
                "It holds energy for {supply}. That works from anywhere on it, here {} from {to}.",
                long(away)
            ))
        } else if nano <= FAR {
            good(format!(
                "{} from {to}, it helps to steady {supply} there: {}.",
                capital(&long(away)),
                in_the_way(nano, FAR)
            ))
        } else {
            unknown(format!(
                "The nearest chip on {supply} is {} away, too far for its quick bursts. The board \
                 doesn't tell what else it is for.",
                long(away)
            ))
        };
        vec![Because { marks: self.line(pad, pin), ..one }]
    }

    /// A capacitor that is near enough to a supply pin.
    fn close(&self, rail: &Rail, near: &Nearest, supply: &str) -> Because {
        let limit = if rail.is_switching { FAR_FOR_SWITCHING } else { FAR };
        let what = match rail.is_switching {
            true => "The current of this regulator jumps through it, so it has to be close",
            false => "The quick bursts of current come from it, so it has to be close",
        };
        let says = format!(
            "{} from {} on {supply}. {what}: {}.",
            capital(&long(near.away)),
            self.advisor.pin(rail.pin),
            in_the_way(near.inductance, limit)
        );
        Because { marks: self.line(rail.pin, near.pad), ..good(says) }
    }

    /// One that is not. `is_own` if it is the capacitor that is asked about, not the chip.
    fn far(&self, rail: &Rail, near: &Nearest, is_own: bool) -> Because {
        let limit = if rail.is_switching { FAR_FOR_SWITCHING } else { FAR };
        let pin = self.advisor.pin(rail.pin);
        let supply = self.advisor.name(rail.net);
        let who = match is_own {
            true => format!("Nothing on {supply} is closer to {pin} than this"),
            false => format!("The nearest capacitor on {supply} is {}", self.name(near.pad.part)),
        };
        let says = format!(
            "{who}, but {} are too far for its quick bursts: {} nH in the way, and up to {} are \
             fine.",
            long(near.away),
            number(near.inductance, if near.inductance < 9.95 { 1 } else { 0 }),
            number(limit, 0)
        );
        let fix = self.advisor.move_nearer(self.board, rail, &|r| self.at(r));
        Because { marks: self.line(rail.pin, near.pad), fix, ..flaw(says) }
    }

    /// What it does for a pin of another part, apart from holding energy.
    fn serves(&self, part: u32) -> Vec<Because> {
        let a = self.advisor;
        let is_done = a.ground_pad(part).is_some();
        let is_told = |b: &Bond| {
            let holds =
                matches!(b.kind, BondKind::Decoupling | BondKind::Bulk | BondKind::HotLoop);
            !(is_done && holds)
        };
        let own = a.roles.bonds.iter().filter(|b| b.from.part == part && is_told(b));
        let mut own: Vec<&Bond> = own.collect();
        own.sort_by(|x, y| self.away(x.from, x.to).total_cmp(&self.away(y.from, y.to)));
        // One for each kind of help is enough.
        let mut kinds: Vec<BondKind> = Vec::new();
        own.retain(|b| !kinds.contains(&b.kind) && { kinds.push(b.kind); true });
        own.into_iter().filter_map(|b| self.serves_as(b)).collect()
    }

    fn serves_as(&self, b: &Bond) -> Option<Because> {
        let a = self.advisor;
        let away = self.away(b.from, b.to);
        let is_under = self.board.footprints[b.from.part as usize].side
            != self.board.footprints[b.to.part as usize].side;
        let place = match is_under && away < 5.0 {
            true => format!("Under {}, on the other side", a.pin(b.to)),
            false => format!("{} from {}", capital(&long(away)), a.pin(b.to)),
        };
        let (what, limit) = match b.kind {
            BondKind::Decoupling | BondKind::Bulk => ("It steadies the supply there", CLOSE),
            BondKind::HotLoop => {
                ("Switched current jumps through it, and a small loop radiates less", CLOSE)
            }
            BondKind::Switching => {
                ("The voltage between them jumps all the time, so the way has to be short", CLOSE)
            }
            BondKind::Bridge => ("It works between two pins of that part", CLOSE),
            BondKind::Clock => {
                if a.roles.part(b.from).kind == Kind::Crystal {
                    return Some(self.crystal(b, &place));
                }
                ("It gives the beat, and a short way radiates less", crystal::FAR)
            }
            BondKind::ClockLoad => ("It belongs to the clock and makes it swing right", CLOSE),
            BondKind::Sensitive => {
                ("The signal there is weak, and a short way picks up little noise", WEAK)
            }
            BondKind::Filter => return Some(self.smooths(b)),
            BondKind::Protection => return self.protects(b, &place),
        };
        Some(self.close_or_not(b, &place, what, limit))
    }

    fn close_or_not(&self, b: &Bond, place: &str, what: &str, limit: f64) -> Because {
        // Not for less than one can read.
        if self.away(b.from, b.to) < limit + 0.5 {
            let says = format!("{place}. {what}.");
            return Because { marks: self.line(b.from, b.to), ..good(says) };
        }
        let says = format!(
            "{place}. {what}. On most boards it is at most {} away.",
            long(limit)
        );
        let fix = self.nearer(b, limit);
        Because { marks: self.line(b.from, b.to), fix, ..flaw(says) }
    }

    /// A capacitor from a signal to ground. It can serve any part there, such as a button.
    fn smooths(&self, b: &Bond) -> Because {
        let a = self.advisor;
        let on = &a.roles.nets[a.roles.pad(b.from).net.0 as usize].pads;
        let ends = on.iter().copied().filter(|r| !a.roles.part(*r).kind.is_passive());
        let away = |r: &PadRef| self.away(b.from, *r);
        let to = ends.min_by(|x, y| away(x).total_cmp(&away(y))).unwrap_or(b.to);
        let place = format!("{} from {}", capital(&long(away(&to))), a.pin(to));
        self.close_or_not(&Bond { to, ..*b }, &place, "It keeps noise away from there", CLOSE)
    }

    fn crystal(&self, b: &Bond, place: &str) -> Because {
        if let Some(tip) = self.advisor.crystal(self.board, b.from.part) {
            return Because { marks: tip.marks, fix: tip.fix, ..flaw(tip.says) };
        }
        let says = format!(
            "{place}. Its signal is weak, so the way has to be short: up to {} works well.",
            long(crystal::NEAR)
        );
        let is_near = self.away(b.from, b.to) <= crystal::NEAR;
        Because { marks: self.line(b.from, b.to), ..if is_near { good(says) } else { fact(says) } }
    }

    /// Whether a surge gets to a protection before it gets to what is protected.
    fn protects(&self, b: &Bond, place: &str) -> Option<Because> {
        let a = self.advisor;
        let net = a.roles.pad(b.from).net;
        let on = a.roles.nets.get(net.0 as usize)?.pads.iter().copied();
        let on: Vec<PadRef> = on.collect();
        let nearest = |to: PadRef, is_it: &dyn Fn(Kind) -> bool| {
            let all = on.iter().copied().filter(|r| is_it(a.roles.part(*r).kind));
            all.min_by(|x, y| self.away(to, *x).total_cmp(&self.away(to, *y)))
        };
        // The bond names one connector, but the nearest is where it comes in.
        let door = nearest(b.from, &|k| k == Kind::Connector).unwrap_or(b.to);
        let place = match door == b.to {
            true => place.to_owned(),
            false => format!("{} from {}", capital(&long(self.away(b.from, door))), a.pin(door)),
        };
        let own = self.away(b.from, door);
        let marks = self.line(b.from, door);
        let one = match nearest(door, &|k| k.is_chip()) {
            Some(chip) if self.away(chip, door) < own - AHEAD => {
                let says = format!(
                    "{} is closer to {} than this, {} instead of {}. A surge gets there first.",
                    a.pin(chip),
                    a.pin(door),
                    long(self.away(chip, door)),
                    long(own)
                );
                Because { fix: self.nearer(&Bond { to: door, ..*b }, own * 0.5), ..flaw(capital(&says)) }
            }
            Some(chip) => good(format!(
                "{place}, where surges come in, and before {}, which is {} away from there.",
                a.pin(chip),
                long(self.away(chip, door))
            )),
            None => good(format!("{place}, where surges come in.")),
        };
        Some(Because { marks, ..one })
    }

    /// Brings a part to the pin that it is for, if there is room and nothing holds it.
    fn nearer(&self, b: &Bond, limit: f64) -> Option<Fix> {
        if !self.advisor.is_free(self.board, b.from.part) {
            return None;
        }
        let shift = self.advisor.bring(self.board, b.from, self.at(b.to))?;
        let there = shift.moved(self.at(b.from));
        if mm(there, self.at(b.to)) > limit {
            return None;
        }
        let label = format!("Move {} to {}", self.name(b.from.part), self.name(b.to.part));
        Some(Fix::board(&label, move |e| shift.apply(e)).with_ghost(vec![Mark::point(there)]))
    }

    /// Whether a chip has what it needs for its supplies near it.
    fn lives(&self, part: u32) -> Vec<Because> {
        let own: Vec<&Rail> = self.rails.iter().filter(|r| r.pin.part == part).collect();
        let mut all = Vec::new();
        let mut worst: Option<(&Rail, &Nearest)> = None;
        let mut fine = 0;
        for rail in &own {
            let Some(near) = &rail.nearest else {
                let supply = self.advisor.name(rail.net);
                all.push(flaw(format!(
                    "It has no capacitor on {supply}. Its quick bursts of current need one right \
                     at {}, such as 100 nF to ground.",
                    self.advisor.pin(rail.pin)
                )));
                continue;
            };
            if near.is_far(rail.is_switching) {
                all.push(self.far(rail, near, false));
                continue;
            }
            fine += 1;
            let is_worse = |w: (&Rail, &Nearest)| {
                near.excess(rail.is_switching) > w.1.excess(w.0.is_switching)
            };
            if worst.is_none_or(is_worse) {
                worst = Some((rail, near));
            }
        }
        if let Some((rail, near)) = worst {
            let limit = if rail.is_switching { FAR_FOR_SWITCHING } else { FAR };
            let (name, supply) = (self.name(near.pad.part), self.advisor.name(rail.net));
            let way = in_the_way(near.inductance, limit);
            let away = long(near.away);
            let says = match fine {
                1 => format!("{name} steadies {supply} for it from {away} away: {way}."),
                _ => format!(
                    "{fine} supplies have a capacitor near enough. The farthest is {name} on \
                     {supply}, {away} away: {way}.",
                ),
            };
            all.push(Because { marks: self.line(rail.pin, near.pad), ..good(says) });
        }
        all
    }

    /// How warm others make a part that minds it.
    fn warmth(&self, part: u32) -> Option<Because> {
        let kind = self.advisor.roles.parts[part as usize].kind;
        let f = &self.board.footprints[part as usize];
        let minds = minds(f, kind)?;
        let watts = self.watts?;
        let middle = |i: usize| self.board.footprints[i].transform.translate;
        let own = middle(part as usize);
        let hot = watts.iter().enumerate();
        // Modules on connectors stand above the board and warm the air.
        let is_on_board = |i: usize| self.advisor.roles.parts[i].kind != Kind::Connector;
        let hot = hot.filter(|(i, w)| *i != part as usize && **w >= LITTLE && is_on_board(*i));
        let warms = |(i, w): (usize, &f64)| (i, *w, self.spread.degrees(*w, mm(middle(i), own)));
        let all: Vec<(usize, f64, f64)> = hot.map(warms).collect();
        let (i, watts, _) = *all.iter().max_by(|a, b| a.2.total_cmp(&b.2))?;
        let degrees: f64 = all.iter().map(|a| a.2).sum();
        let (limit, cost) = match kind {
            _ if minds >= 1.0 => (WRONG, Some("It would measure that warmth")),
            Kind::Capacitor => (WARM, Some("Each 10 °C more halve its life")),
            // It gets a little less exact, which only its data sheet can call too much.
            _ => (WARM, None),
        };
        let name = self.name(i as u32);
        let from = format!(
            "{name} makes up to {} W, {} away",
            number(watts, if watts < 1.0 { 2 } else { 1 }),
            long(mm(middle(i), own))
        );
        let marks = vec![Mark::line(vec![middle(i), own])];
        let others = if all.len() > 1 { "With all others, this" } else { "This" };
        if degrees >= limit {
            let says = format!("{from}. {others} gets about {} °C warmer.", number(degrees, 0));
            let one = match cost {
                Some(cost) => flaw(format!("{says} {cost}.")),
                None => fact(format!("{says} That makes it a little less exact.")),
            };
            return Some(Because { marks, ..one });
        }
        let says = match degrees < COOL {
            true => format!("Away from the heat: {from}, doesn't warm it."),
            false => {
                format!("Away from the heat: {from}, warms it by only {} °C.", number(degrees, 0))
            }
        };
        (degrees >= 0.1).then(|| Because { marks, ..good(says) })
    }

    /// What it is connected to most, for parts with no other reason.
    fn neighbour(&self, part: u32) -> Option<Because> {
        let a = self.advisor;
        let own = &a.roles.parts[part as usize];
        // For each part the nets in common, and the two pads that are farthest apart.
        let mut shared: HashMap<u32, (usize, f64, PadRef, PadRef)> = HashMap::new();
        for (net, pad) in self.signals(part) {
            let mut nearest: HashMap<u32, (f64, PadRef)> = HashMap::new();
            for &r in a.roles.nets[net.0 as usize].pads.iter().filter(|r| r.part != part) {
                let away = self.away(pad, r);
                let e = nearest.entry(r.part).or_insert((away, r));
                if away < e.0 {
                    *e = (away, r);
                }
            }
            for (other, (away, r)) in nearest {
                let e = shared.entry(other).or_insert((0, 0.0, pad, r));
                *e = if away >= e.1 { (e.0 + 1, away, pad, r) } else { (e.0 + 1, e.1, e.2, e.3) };
            }
        }
        let near = |x: &(usize, f64, PadRef, PadRef)| x.1;
        let best = shared.into_iter().max_by(|(i, x), (j, y)| {
            x.0.cmp(&y.0).then(near(y).total_cmp(&near(x))).then(j.cmp(i))
        });
        let Some((other, (n, away, from, to))) = best else {
            let is_supplied = own.pads.iter().any(|p| p.net != NetId::NONE);
            return (!is_supplied).then(|| {
                unknown("Nothing is connected to it, so the board doesn't tell why it is here.")
            });
        };
        let name = self.name(other);
        let says = match n {
            1 => format!("It is connected to {name}, {} away.", long(away)),
            _ => format!(
                "It has {} to {name}. The longest goes over {}.",
                count(n, "connection"),
                long(away)
            ),
        };
        Some(Because { marks: self.line(from, to), ..fact(says) })
    }

    /// The nets of a part that are neither supply nor ground, each once.
    fn signals(&self, part: u32) -> Vec<(NetId, PadRef)> {
        let pads = self.advisor.roles.parts[part as usize].pads.iter().zip(0..);
        let mut all: Vec<(NetId, PadRef)> = pads
            .filter(|(p, _)| self.advisor.roles.kind(p.net) == NetKind::Signal)
            .map(|(p, pad)| (p.net, PadRef { part, pad }))
            .collect();
        all.sort_unstable();
        all.dedup_by_key(|x| x.0);
        all
    }

    /// Whether a part with two pads, on which nothing hangs yet, would be better the other way
    /// round.
    fn turned(&self, part: u32) -> Option<Because> {
        let a = self.advisor;
        let own = &a.roles.parts[part as usize];
        if own.pads.len() != 2 || !a.is_free(self.board, part) || own.kind == Kind::Connector {
            return None;
        }
        let places = [0, 1].map(|pad| self.at(PadRef { part, pad }));
        // Ground is everywhere once it is poured, and so are supplies with an area.
        let is_poured = |net: NetId| {
            let is_ground = a.roles.kind(net) == NetKind::Ground;
            is_ground || self.board.zones.iter().any(|z| z.net == net && z.keepout.is_none())
        };
        let cost = |pad: usize, from: Pt| {
            let net = own.pads[pad].net;
            if is_poured(net) {
                return 0.0;
            }
            let others = a.roles.nets.get(net.0 as usize).map_or(&[][..], |n| &n.pads);
            let others = others.iter().filter(|r| r.part != part);
            others.map(|r| mm(self.at(*r), from)).min_by(f64::total_cmp).unwrap_or(0.0)
        };
        let now = cost(0, places[0]) + cost(1, places[1]);
        let then = cost(0, places[1]) + cost(1, places[0]);
        let saves = now - then;
        if saves < SAVES.0 || saves < SAVES.1 * now {
            return None;
        }
        let about = between(places[0], places[1], 0.5);
        let shift = Shift::half_turn(&self.board.footprints[part as usize], about);
        let label = format!("Turn {} round", own.reference);
        let fix = Fix::board(&label, move |e| shift.apply(e));
        let says = format!("Turned round, its connections would be {} shorter.", long(saves));
        Some(Because { fix: Some(fix), ..flaw(says) })
    }

    /// The parts that are here because of this one.
    fn helpers(&self, part: u32) -> Option<Because> {
        if self.advisor.roles.parts[part as usize].kind.is_passive() {
            return None;
        }
        let bonds = self.advisor.roles.bonds.iter().filter(|b| b.to.part == part);
        let near = bonds.filter(|b| self.away(b.from, b.to) <= CLOSE);
        let mut names: Vec<String> = Vec::new();
        for name in near.map(|b| self.name(b.from.part)) {
            if !names.iter().any(|n| n == name) {
                names.push(name.to_owned());
            }
        }
        let verb = if names.len() == 1 { "is" } else { "are" };
        (!names.is_empty()).then(|| fact(format!("{} {verb} close by to serve it.", list(&names))))
    }

}

/// How much inductance is between a capacitor and its chip. A little more than the limit can be the
/// error of the estimate.
fn in_the_way(nano: f64, limit: f64) -> String {
    if nano > limit {
        return format!("about {} nH in the way, the most that is fine", number(limit, 0));
    }
    format!("{} nH in the way, and up to {} are fine", number(nano, 1), number(limit, 0))
}
