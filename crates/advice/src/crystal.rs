//! Whether crystals are near their chips.
//!
//! A crystal gives a weak signal at a pin that hardly loads it, so a long way there picks up noise
//! and sends some out. No formula says how much is too much. Makers of chips ask for a few
//! millimetres.

use crate::text::number;
use crate::{Advisor, mm};
use ecad_board::Board;
use ecad_geom::Pt;
use ecad_guide::{Basis, Fix, Level, Mark, Tip};
use ecad_intent::Bus;
use ecad_roles::{BondKind, Kind, PadRef};

/// From here on it is worth a word, in millimetres. On finished boards of the last years they are
/// at most 8 mm away.
pub(crate) const FAR: f64 = 15.0;
/// Where it should be, in millimetres.
pub(crate) const NEAR: f64 = 10.0;

impl Advisor {
    pub(crate) fn crystals(&self, board: &Board) -> Vec<Tip> {
        let crystals = (0..self.roles.parts.len() as u32)
            .filter(|&i| self.roles.parts[i as usize].kind == Kind::Crystal);
        crystals.filter_map(|i| self.crystal(board, i)).collect()
    }

    pub(crate) fn crystal(&self, board: &Board, crystal: u32) -> Option<Tip> {
        let at = |r: PadRef| board.footprints[r.part as usize].pads[r.pad as usize].position;
        let pads = self.roles.parts[crystal as usize].pads.iter().enumerate();
        let own = pads.filter(|(_, p)| {
            self.intent.nets.get(p.net.0 as usize).is_some_and(|n| n.bus == Bus::Crystal)
        });
        let pairs = own.flat_map(|(pad, p)| {
            let own = PadRef { part: crystal, pad: pad as u32 };
            let others = self.roles.nets[p.net.0 as usize].pads.iter();
            let chips = others.filter(|r| self.roles.part(**r).kind.is_chip());
            chips.map(move |&chip| (own, chip))
        });
        let away = |p: &(PadRef, PadRef)| mm(at(p.0), at(p.1));
        let (own, pin) = pairs.min_by(|a, b| away(a).total_cmp(&away(b)).then(a.cmp(b)))?;
        let far = away(&(own, pin));
        // What is not on the board yet is told elsewhere.
        if far <= FAR || !self.room.is_inside(at(own)) || !self.room.is_inside(at(pin)) {
            return None;
        }
        let [name, chip] = [own, pin].map(|r| &*self.roles.part(r).reference);
        let says = format!(
            "The {} mm between them pick up noise and send some out, because the signal of a crystal is weak. It works best within {} mm.",
            number(far, 0),
            number(NEAR, 0)
        );
        let tip = Tip::new("far-crystal", Level::Advice, format!("{name} is far from {chip}"));
        let tip = tip
            .says(says)
            .basis(Basis::RuleOfThumb)
            .lesson("crystal")
            .about([own, pin].map(|r| self.roles.part(r).node))
            .marks(vec![Mark::line(vec![at(own), at(pin)])]);
        let fix = self.bring_crystal(board, own, at(pin), &format!("Move {name} to {chip}"));
        Some(Tip { fix, ..tip })
    }

    /// Moves a crystal, and the capacitors that belong to it along with it.
    fn bring_crystal(&self, board: &Board, crystal: PadRef, to: Pt, label: &str) -> Option<Fix> {
        let loads = self.roles.bonds.iter();
        let loads: Vec<(PadRef, PadRef)> = loads
            .filter(|b| b.kind == BondKind::ClockLoad && b.to.part == crystal.part)
            .map(|b| (b.from, b.to))
            .collect();
        let mut parts = loads.iter().map(|l| l.0.part).chain([crystal.part]);
        if !parts.all(|p| self.is_free(board, p)) {
            return None;
        }
        let first = self.bring(board, crystal, to)?;
        let own = |r: PadRef| board.footprints[r.part as usize].pads[r.pad as usize].position;
        let there = first.moved(own(crystal));
        if mm(there, to) > NEAR {
            return None;
        }
        let mut shifts = vec![first];
        let mut trial = board.clone();
        trial.edit(label, |e| first.apply(e)).ok()?;
        for (load, pad) in loads {
            let target = first.moved(own(pad));
            let shift = self.bring(&trial, load, target)?;
            trial.edit(label, |e| shift.apply(e)).ok()?;
            shifts.push(shift);
        }
        let change = move |e: &mut ecad_board::Edit| shifts.iter().try_for_each(|s| s.apply(e));
        Some(Fix::board(label, change).with_ghost(vec![Mark::point(there)]))
    }
}
