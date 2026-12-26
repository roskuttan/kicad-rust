//! Advice about signals, power and noise, worked out from the board itself: from its layer stack,
//! its copper and what its nets are for.
//!
//! [`Advisor::new`] looks at a board once. Then [`Advisor::places`] and [`Advisor::tracks`] give tips
//! for all that is on it, [`Advisor::drawn`] for tracks that are just being drawn, and
//! [`Advisor::sizes`] says how wide a new track should be. Everything is calculated, nothing is
//! guessed by a model, and what hardly matters is left out: a flaw has to throw back a tenth of the
//! signal to be worth a word.

mod around;
mod bare;
mod chain;
mod copper;
mod crystal;
mod flow;
mod impedance;
mod names;
mod noise;
mod part;
mod picture;
mod power;
mod room;
mod route;
mod ruled;
mod run;
mod sheet;
mod shift;
mod signal;
mod supply;
mod text;
mod why;
pub mod wiring;

pub use chain::SIDE_WAY;
pub use impedance::{Fit, Reason, Sizing, snap};
pub use names::names;
pub use part::Parts;
pub use why::{About, Because, Currents, Flaw, Judgement, Laid, Verdict};

use ecad_board::{Board, Layer, NetId, Track, Via};
use ecad_geom::{MM, Nm, Pt};
use ecad_guide::{Basis, Fix, Level, Tip};
use ecad_intent::Intent;
use ecad_roles::Roles;
use ecad_rules::Rules;
use ecad_signal::{Known, Lines, Stack};
use ecad_stackup::Purpose;
use picture::{Hole, Picture, Piece};
use room::Room;
use ruled::Ruled;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

/// How far apart two points are, in millimetres.
fn mm(a: Pt, b: Pt) -> f64 {
    a.distance(b) / f64::from(MM)
}

/// Knows a board well enough to give advice about it. It holds for the board as it was; make a new
/// one with [`Advisor::again`] after a change.
pub struct Advisor {
    pub lines: Arc<Lines>,
    pub intent: Intent,
    pub roles: Roles,
    picture: Picture,
    room: Room,
    names: Vec<String>,
    /// The pads of each net.
    ends: Vec<Vec<route::End>>,
    /// Widths and gaps that the board's settings give for nets and layers.
    profiles: HashMap<(NetId, Layer), (Nm, Nm)>,
    ruled: HashMap<(NetId, Layer), Ruled>,
    least_width: Nm,
    /// What the copper layers are meant for, for a board on which nothing is poured yet.
    planned: Vec<Purpose>,
    loud: OnceLock<noise::Loud>,
}

impl Advisor {
    pub fn new(board: &Board, rules: &Rules) -> Advisor {
        Advisor::with(board, rules, None)
    }

    /// Looks at the board anew, but keeps what was calculated about its layers.
    pub fn again(&self, board: &Board, rules: &Rules) -> Advisor {
        Advisor::with(board, rules, Some(&self.lines))
    }

    fn with(board: &Board, rules: &Rules, known: Option<&Arc<Lines>>) -> Advisor {
        let roles = Roles::of(board);
        let intent = Intent::of(board, &roles, rules);
        let inside = ecad_shape::closed::board_area(board, 5000).area;
        let picture = Picture::of(board, &roles, inside.area().abs() / 1e12);
        let stack = Stack::of(board);
        let known = known.filter(|l| l.stack == stack).cloned();
        Advisor {
            lines: known.unwrap_or_else(|| Arc::new(Lines::new(stack))),
            room: Room::of(board, rules, inside),
            ends: route::ends(board, &roles),
            profiles: profiles(board, rules),
            ruled: ruled::of(board, rules, &intent),
            names: board.nets.clone(),
            least_width: rules.settings.setup.track_width.max(75_000),
            planned: ecad_stackup::planned(board).into_iter().map(|p| p.1).collect(),
            loud: OnceLock::new(),
            intent,
            roles,
            picture,
        }
    }

    /// Tips for all tracks. `board` is the one that this was made for. Uses the threads of the pool
    /// it is called in.
    pub fn tracks(&self, board: &Board) -> Vec<Tip> {
        let mut tips = self.supplies(board);
        tips.extend(self.stack(board));
        let bare = self.bare(board);
        self.signals(&mut tips);
        // Ground changes all impedances, so it comes first.
        if bare.as_ref().is_some_and(|t| t.fix.is_some()) {
            tips.retain(|t| t.key != "impedance");
        }
        tips.extend(bare);
        tips.extend(self.branches());
        tips.extend(self.weak_signals());
        tips
    }

    /// Tips for copper that is being drawn and not yet on the board. With a pair, give the tracks
    /// of both lines.
    pub fn drawn(&self, tracks: &[Track], vias: &[Via]) -> Vec<Tip> {
        struct Own {
            net: NetId,
            tracks: Vec<Track>,
            pieces: Vec<Piece>,
            vias: Vec<Hole>,
        }
        let mut nets: Vec<Own> = Vec::new();
        for t in tracks {
            match nets.iter_mut().find(|n| n.net == t.net) {
                Some(n) => n.tracks.push(t.clone()),
                None => nets.push(Own {
                    net: t.net,
                    tracks: vec![t.clone()],
                    pieces: Vec::new(),
                    vias: Vec::new(),
                }),
            }
        }
        for own in &mut nets {
            own.pieces = picture::pieces(&own.tracks, &self.picture.layers);
            own.vias = vias
                .iter()
                .filter(|v| v.net == own.net)
                .filter_map(|v| self.picture.via(v))
                .collect();
        }
        let mut tips = Vec::new();
        for own in &nets {
            tips.extend(self.noise_of(own.net, &own.tracks));
            tips.extend(self.bare_of(own.net, &own.tracks));
            let it = self.intent.net(own.net);
            if !it.bus.is_fast() {
                continue;
            }
            let drawn = nets.iter().find(|o| Some(o.net) == it.partner);
            let drawn =
                drawn.map(|o| signal::Partner { net: o.net, pieces: &o.pieces, vias: &o.vias });
            let partner = drawn.or_else(|| self.partner(own.net));
            self.signal(
                signal::Net { net: own.net, tracks: &own.tracks, vias: &own.vias, partner },
                &mut tips,
            );
        }
        tips
    }

    /// Whether the heights between the layers are a guess that says nothing about impedances. With
    /// two layers the thickness of the board says it all.
    fn guesses_stack(&self) -> bool {
        self.lines.stack.known != Known::Described && self.picture.layers.len() > 2
    }

    fn stack(&self, board: &Board) -> Option<Tip> {
        let nets = self.intent.nets.iter().enumerate();
        let with_ohms =
            nets.filter(|(i, n)| n.ohms.is_some() && !self.picture.tracks[*i].is_empty());
        let count = with_ohms.count();
        if count == 0 || !self.guesses_stack() {
            return None;
        }
        let usual = ecad_stackup::usual(board);
        let from = match &usual {
            Some(choice) => choice.why.clone(),
            None => "Enter in the board setup what your board maker gives".to_owned(),
        };
        let says = format!(
            "The right width of {} depends on how far the layers are apart. {from}.",
            text::count(count, "fast track"),
        );
        let tip = Tip::new("layer-stack", Level::Advice, "The layer stack is not filled in");
        let tip = tip.says(says).basis(Basis::Fact).lesson("impedance");
        Some(match usual {
            Some(choice) => {
                let (stackup, thickness) = ecad_stackup::stackup(&board.doc, &choice);
                let label = format!("Take that of {}", choice.build.maker);
                tip.fix(Fix::board(&label, move |e| e.set_stackup(&stackup, thickness)))
            }
            None => tip,
        })
    }

    /// The name of a net as people know it, without the sheets it is on.
    fn name(&self, net: NetId) -> String {
        text::net(&ecad_sexpr::markup::unescape(&self.names[net.0 as usize]))
    }
}

/// The sizes for impedances that a board has in its settings.
fn profiles(board: &Board, rules: &Rules) -> HashMap<(NetId, Layer), (Nm, Nm)> {
    let mut out = HashMap::new();
    let all = &rules.settings.tuning_profiles;
    for net in (0..board.nets.len() as u32).map(NetId) {
        let Some(name) = rules.net_class(net).tuning_profile() else { continue };
        for l in all.iter().filter(|p| p.name == name).flat_map(|p| &p.layers) {
            if let Some(layer) = l.layer.filter(|_| l.width > 0) {
                out.insert((net, layer), (l.width, l.gap));
            }
        }
    }
    out
}
