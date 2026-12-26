//! Tracks make way for a part that moves, and go along with it. The router works on a thread of
//! its own. Until it has said something, the tracks simply follow (`follow.rs`).

use crate::app::{App, Wake};
use crate::beside::{self, News};
use crate::clashes::Stand;
use crate::document::{Document, Target};
use crate::lane::{blank_like, draw};
use crate::moving::{Moving, Step};
use ecad_board::{Board, NetId};
use ecad_geom::{Angle, Pt};
use ecad_route::{Changes, Place, Pose, Router, Settings};
use ecad_rules::Rules;
use ecad_scene::{Scene, Source};
use ecad_shape::Places;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

/// How long the router may look while the pointer is on its way.
const QUICK: Duration = Duration::from_millis(80);
/// The same once it rests, or when the part is put down.
const THOROUGH: Duration = Duration::from_millis(1500);
/// If that was not enough for a part that was put down. One can go on without waiting for it.
const STUBBORN: Duration = Duration::from_secs(10);
/// The pointer rests when it has not moved for so long.
const REST: Duration = Duration::from_millis(120);
/// How long a frame waits for an answer, so that the tracks are where the part is.
const WAIT: Duration = Duration::from_millis(4);
/// Parts with more pads than this together just move.
const MOST_PADS: usize = 3000;

#[derive(Clone)]
pub(crate) enum Ask {
    To(Stand),
    /// It stays there, so it may take longer.
    Put(Stand),
}

/// How it all would be with the parts at a place.
pub(crate) struct Answer {
    stand: Stand,
    changes: Changes,
    /// Tracks and vias in their new places.
    shown: Scene,
    /// What is not connected any more, as there is no way.
    pub open: Vec<(NetId, Pt)>,
    /// Looking longer does not help.
    pub is_final: bool,
}

/// The thread, seen from the window. It ends when this goes away.
pub(crate) struct Aside {
    lane: beside::Lane<Ask, Answer, ()>,
    asked: Stand,
    pub answer: Option<Answer>,
}

impl Aside {
    fn new(board: Arc<Board>, load: Load, settings: Settings, wake: Wake) -> Aside {
        let lane = beside::Lane::new(wake, move |asked, tell| {
            work(&board, &load, settings, asked, tell);
            None
        });
        Aside { lane, asked: Stand::default(), answer: None }
    }

    /// The answer for a place, if it is there already.
    pub fn at(&self, stand: &Stand) -> Option<&Answer> {
        self.answer.as_ref().filter(|a| a.stand == *stand)
    }

    /// Tracks as they run now. None until the router has said something.
    pub fn shown(&self) -> Option<&Scene> {
        self.answer.as_ref().map(|a| &a.shown)
    }
}

/// What moves.
struct Load {
    parts: Vec<u32>,
    others: Vec<Place>,
    about: Pt,
}

fn work(
    board: &Board,
    load: &Load,
    settings: Settings,
    asked: &Receiver<Ask>,
    tell: &mut dyn FnMut(Answer, usize) -> bool,
) {
    let rules = Rules::load(board, &Places::new(board));
    let places = Places::with_rules(board, &rules);
    let mut router = Router::new(rules.on(board, &places), settings);
    router.start_carry(&load.parts, &load.others);
    let mut blank = blank_like(board);
    let mut look = |stand: Stand, patience: Duration| {
        let start = Instant::now();
        router.carry_to(&stand.pose(load.about), patience);
        // More time only helps if it ran out.
        let is_final = router.is_ok() || start.elapsed() < patience;
        let changes = router.changes();
        let shown = draw(&mut blank, changes.shown().cloned().collect());
        Answer { stand, changes, shown, open: router.open_ends(), is_final }
    };
    let mut count = 0;
    // Where it could look once more.
    let mut again: Option<Stand> = None;
    loop {
        let first = match &again {
            Some(_) => asked.recv_timeout(REST),
            None => asked.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let mut is_put = false;
        let (stand, patience) = match first {
            Ok(first) => {
                let all = std::iter::once(first).chain(asked.try_iter());
                let last = all.inspect(|_| count += 1).last();
                match last {
                    Some(Ask::To(stand)) => (stand, QUICK),
                    Some(Ask::Put(stand)) => {
                        is_put = true;
                        (stand, THOROUGH)
                    }
                    None => return,
                }
            }
            Err(RecvTimeoutError::Timeout) => match again.take() {
                Some(stand) => (stand, THOROUGH),
                None => continue,
            },
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let answer = look(stand, patience);
        let (stand, open) = (answer.stand.clone(), answer.open.len());
        let could_be_better = !answer.is_final;
        again = (could_be_better && patience == QUICK).then(|| stand.clone());
        if !tell(answer, count) {
            return;
        }
        if is_put && could_be_better {
            let mut answer = look(stand, STUBBORN);
            if answer.open.len() > open {
                answer = look(answer.stand, THOROUGH);
            }
            answer.is_final = true;
            if !tell(answer, count) {
                return;
            }
        }
    }
}

impl Stand {
    /// The same for the router.
    fn pose(&self, about: Pt) -> Pose {
        let (mut turn, mut is_flipped) = (0.0, false);
        for step in &self.steps {
            match step {
                Step::Turn(n) => turn += 90.0 * f64::from(*n),
                Step::Flip => (turn, is_flipped) = (-turn, !is_flipped),
                Step::Over => (turn, is_flipped) = (180.0 - turn, !is_flipped),
            }
        }
        Pose { about, is_flipped, turn: Angle(turn).normalized(), by: self.by }
    }
}

/// What the router can take along: parts, and tracks and vias that were selected with them.
fn load(doc: &Document, targets: &[Target], about: Pt) -> Option<Load> {
    let mut load = Load { parts: Vec::new(), others: Vec::new(), about };
    for t in targets {
        match *t {
            Target::Part(p) => load.parts.push(p),
            Target::Item(i) => load.others.extend(match doc.item(i).source {
                Source::Track(n) => Some(Place::Track(n)),
                Source::Via(n) => Some(Place::Via(n)),
                Source::Zone(n) => Some(Place::Zone(None, n)),
                Source::Shape(n) => Some(Place::Shape(None, n)),
                _ => None,
            }),
            Target::Net(_) => {}
        }
    }
    let pads = load.parts.iter().map(|&p| doc.board.footprints[p as usize].pads.len());
    let pads: usize = pads.sum();
    (1..=MOST_PADS).contains(&pads).then_some(load)
}

impl App {
    /// Starts the router for what moves, if there is something for it to do.
    pub(crate) fn make_way(&self, doc: &Document, m: &mut Moving) {
        m.aside = None;
        if m.copy || !self.take_tracks || doc.is_schematic() {
            return;
        }
        let Some(load) = load(doc, m.asked_for(), m.anchor()) else { return };
        let settings = self.habits.ways.settings();
        m.aside = Some(Aside::new(doc.board.clone(), load, settings, self.wake.clone()));
    }

    /// Asks where the tracks go, and takes in the answers.
    pub(crate) fn look_aside(&mut self) {
        let Some(mut m) = self.moving.take() else { return };
        let stand = m.stand();
        if let Some(a) = m.aside.as_mut().filter(|a| a.asked != stand) {
            a.asked = stand.clone();
            a.lane.ask(Ask::To(stand));
        }
        let heard = self.hear_aside(&mut m, Instant::now() + WAIT);
        let lands = m.lands && m.aside.as_ref().is_none_or(|a| has_landed(a, &m.stand()));
        self.moving = Some(m);
        if lands {
            self.land();
        } else if heard {
            self.pass(0.0);
        }
    }

    fn hear_aside(&mut self, m: &mut Moving, until: Instant) -> bool {
        let mut heard = false;
        while let Some(a) = &mut m.aside {
            match a.lane.hear(until) {
                Ok(News::Now(answer, _)) => {
                    a.answer = Some(answer);
                    heard = true;
                }
                Ok(News::Done(..)) | Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => {
                    m.aside = None;
                    self.tell("The router stopped, so the tracks only follow".to_owned(), true);
                    heard = true;
                }
            }
        }
        if heard {
            if let Some(doc) = &self.doc {
                m.take_answer(doc);
            }
            self.changed.hidden = true;
            self.changed.selection = true;
            self.changed.hover = true;
        }
        heard
    }

    /// Whether something was put down, but still waits for the router.
    pub fn is_landing(&self) -> bool {
        self.moving.as_ref().is_some_and(|m| m.lands)
    }

    /// Waits for the last answer of the router, then puts what moves down.
    pub(crate) fn begin_landing(&mut self) {
        let Some(m) = &mut self.moving else { return };
        m.lands = true;
        let stand = m.stand();
        if let Some(a) = m.aside.as_mut().filter(|a| !has_landed(a, &stand)) {
            a.asked = stand.clone();
            a.lane.ask(Ask::Put(stand));
        }
        self.look_aside();
    }

    /// Does not let go before what was put down is on the board.
    pub(crate) fn settle_move(&mut self) {
        let until = Instant::now() + 2 * THOROUGH;
        while let Some(mut m) = self.moving.take_if(|m| m.lands) {
            let has_answer = |m: &Moving| m.aside.as_ref().is_none_or(|a| a.at(&m.stand()).is_some());
            if !has_answer(&m) && Instant::now() >= until {
                m.aside = None;
            } else if !has_answer(&m) {
                self.hear_aside(&mut m, until);
            }
            let lands = has_answer(&m);
            self.moving = Some(m);
            if lands {
                self.land();
            }
        }
    }

    /// Puts the parts down, with the tracks as the router found them.
    fn land(&mut self) {
        let Some(m) = self.moving.take() else { return };
        self.changed.hidden = true;
        let found = m.aside.as_ref().and_then(|a| a.at(&m.stand()));
        let words = found.and_then(|a| self.open_words(&a.open));
        let before = found.and(self.doc.as_ref()).and_then(|d| d.board_to_join());
        self.put(m);
        if let Some(doc) = &mut self.doc {
            doc.join_again_later(before);
        }
        if let Some(words) = words {
            self.tell(format!("{words}. Ctrl Z takes it back"), true);
        }
    }

    /// Which tracks have no room.
    pub(crate) fn open_words(&self, open: &[(NetId, Pt)]) -> Option<String> {
        let doc = self.doc.as_ref()?;
        let mut nets: Vec<NetId> = open.iter().map(|o| o.0).collect();
        nets.sort_unstable();
        nets.dedup();
        let names: Vec<&str> = nets.iter().map(|&n| doc.net_name(n)).collect();
        Some(match names.as_slice() {
            [] => return None,
            [one] => format!("No room here for a track of {one}"),
            [one, two] => format!("No room here for tracks of {one} and {two}"),
            [one, two, rest @ ..] => {
                format!("No room here for tracks of {one}, {two} and {} more", rest.len())
            }
        })
    }
}

/// Whether there is nothing more to wait for.
fn has_landed(aside: &Aside, stand: &Stand) -> bool {
    aside.at(stand).is_some_and(|a| a.is_final)
}

impl Answer {
    pub fn changes(&self) -> &Changes {
        &self.changes
    }
}
