//! What is known about signals while a track is laid: how wide it should be and why, and what is
//! wrong with it. It is worked out in the background, one thing at a time, so that whatever is
//! out of date by then is never asked for.

use crate::app::{App, Wake};
use crate::document::Document;
use crate::guide::Guide;
use crate::lane::Own;
use ecad_advice::{Advisor, Reason, Sizing};
use ecad_board::{Board, Layer, NetId};
use ecad_compute::Compute;
use ecad_geom::Nm;
use ecad_guide::Tip;
use ecad_route::Place;
use ecad_rules::Rules;
use ecad_shape::Places;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Weak};

enum Found {
    Advisor(Arc<Advisor>),
    Sizing(NetId, Layer, Sizing),
    Tips(Vec<Tip>),
}

#[derive(Default)]
pub(crate) struct Advice {
    /// The board that `advisor` knows, or that it is getting to know.
    board: Weak<Board>,
    advisor: Option<Arc<Advisor>>,
    work: Option<Receiver<Found>>,
    /// Of the last boards, as far as they were needed.
    sizes: HashMap<(NetId, Layer), Sizing>,
    /// For which nets that is so on the board as it is now.
    fresh: Vec<(NetId, Layer)>,
    /// About the track that is being laid.
    pub tips: Vec<Tip>,
    /// What the last tips are about, or will be.
    about: Weak<Own>,
}

impl Advice {
    pub fn is_working(&self) -> bool {
        self.work.is_some()
    }

    /// Takes what was found. Gives `false` if there is nothing new.
    fn hear(&mut self) -> bool {
        let Some(work) = &self.work else { return false };
        match work.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => {}
            Ok(Found::Advisor(a)) => {
                self.advisor = Some(a);
                self.fresh.clear();
            }
            Ok(Found::Sizing(net, layer, sizing)) => {
                self.sizes.insert((net, layer), sizing);
                self.fresh.push((net, layer));
            }
            Ok(Found::Tips(tips)) => self.tips = tips,
        }
        self.work = None;
        true
    }

    fn begin(
        &mut self,
        compute: &Compute,
        wake: &Wake,
        work: impl FnOnce() -> Found + Send + 'static,
    ) {
        let (send, result) = channel();
        let wake = wake.clone();
        compute.pool.spawn(move || {
            if send.send(work()).is_ok() {
                wake();
            }
        });
        self.work = Some(result);
    }

    /// Begins what is needed most. `net` is the one that a track is laid for, or could be.
    fn go_on(
        &mut self,
        board: &Arc<Board>,
        net: Option<(NetId, Layer)>,
        drawn: Option<&Arc<Own>>,
        guide: &Guide,
        compute: &Compute,
        wake: &Wake,
    ) {
        if self.work.is_some() {
            return;
        }
        let now = Arc::downgrade(board);
        if !self.board.ptr_eq(&now) {
            self.board = now;
            let (board, before) = (board.clone(), self.advisor.clone().or_else(|| guide.advisor()));
            return self.begin(compute, wake, move || {
                let rules = Rules::load(&board, &Places::new(&board));
                Found::Advisor(Arc::new(match before {
                    Some(a) => a.again(&board, &rules),
                    None => Advisor::new(&board, &rules),
                }))
            });
        }
        let Some(advisor) = self.advisor.clone() else { return };
        if let Some((net, layer)) = net.filter(|n| !self.fresh.contains(n)) {
            return self.begin(compute, wake, move || {
                Found::Sizing(net, layer, advisor.sizes(net, layer))
            });
        }
        match drawn {
            Some(own) if !self.about.ptr_eq(&Arc::downgrade(own)) => {
                self.about = Arc::downgrade(own);
                let own = own.clone();
                self.begin(compute, wake, move || {
                    Found::Tips(advisor.drawn(&own.tracks, &own.vias))
                });
            }
            Some(_) => {}
            None => self.tips.clear(),
        }
    }
}

impl App {
    /// Goes on with the advice while tracks are laid.
    pub(crate) fn look_for_advice(&mut self) {
        let heard = self.advice.hear();
        let lays = self.laying().is_some() && !self.is_dragging_copper();
        let Some(doc) = self.doc.as_ref().filter(|_| lays) else { return };
        let net = self.track_net().map(|(net, layer, _)| (net, layer));
        let own = self.laying().and_then(|t| t.laid.as_ref()).map(|l| l.own.clone());
        self.advice.go_on(&doc.board, net, own.as_ref(), &self.guide, &self.compute, &self.wake);
        if heard {
            self.keep_sizes();
            self.pass(0.0);
        }
    }

    /// Whether something about the track is still being worked out.
    pub fn is_advising(&self) -> bool {
        self.laying().is_some() && self.advice.is_working()
    }

    /// The tips about the track that is being laid.
    pub fn track_tips(&self) -> &[Tip] {
        &self.advice.tips
    }

    /// The sizes that a track needs, unless the rules say it all or the track goes on with
    /// another one.
    pub(crate) fn needed_sizes(&self) -> Option<Needed<'_>> {
        let (net, layer, from) = self.track_net()?;
        let sizing = self.advice.sizes.get(&(net, layer))?;
        let board = &self.doc.as_ref()?.board;
        let gap = sizing.gap.filter(|_| self.laying().is_some_and(|t| t.takes_pair()));
        let width = match from {
            Some(Place::Track(i)) if board.tracks.get(i as usize)?.layer == layer => return None,
            // What carries a current is wide, but should not reach the pads next to it.
            Some(Place::Pad(f, i)) if matches!(sizing.reason, Reason::Amps { .. }) => {
                let pad = board.footprints.get(f as usize)?.pads.get(i as usize)?;
                let size = pad.stack.on(layer).size;
                sizing.width.min(size.x.min(size.y))
            }
            _ if sizing.reason == Reason::Class && gap.is_none() => return None,
            _ => sizing.width,
        };
        Some(Needed { width, gap, sizing })
    }
}

/// The sizes that a track needs.
pub(crate) struct Needed<'a> {
    pub width: Nm,
    /// Between the lines of a pair.
    pub gap: Option<Nm>,
    /// Without regard to where the track starts.
    pub sizing: &'a Sizing,
}

/// Says in a few words where sizes come from.
pub(crate) fn why(reason: &Reason, doc: &Document) -> String {
    match reason {
        Reason::Class => "From the net class".to_owned(),
        Reason::Profile => "From the impedance table of the board".to_owned(),
        Reason::Rule(name) => format!("From the rule {name}"),
        Reason::Ohms { ohms, bus, over } => {
            let over = over.map_or(String::new(), |l| format!(" over {}", doc.layer_name(l)));
            match *bus {
                "signal" => format!("{ohms} Ω{over}"),
                bus => format!("{ohms} Ω for {bus}{over}"),
            }
        }
        Reason::Amps { amps, degrees } => format!("{amps} A warm it by {degrees} °C"),
    }
}
