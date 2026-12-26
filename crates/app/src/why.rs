//! "Why is it like this?" Reasons for a part, a track or a via, worked out from the board in the
//! background while the answer to "What is this?" is already there.

use crate::app::App;
use crate::theme::{self, Color};
use crate::ui::Ui;
use ecad_advice::{Advisor, Because, Currents, Judgement, Verdict};
use ecad_bench::{Bench, Work};
use ecad_board::{Board, Layer};
use ecad_guide::{Change, Mark};
use ecad_rules::Rules;
use ecad_scene::Source;
use ecad_shape::Places;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, Weak};

/// What has to be known of a board before anything on it can be explained.
struct Known {
    isolation: ecad_isolation::Reasons,
    advisor: Arc<Advisor>,
    /// With all parts at work. `None` if that can't be told.
    currents: Option<Currents>,
    /// The heat of each part then.
    watts: Option<Vec<f64>>,
}

/// Reasons, or where they will come from.
pub(crate) struct Why {
    /// What they are about.
    about: About,
    board: Weak<Board>,
    work: Option<Receiver<(Arc<Known>, Found)>>,
    pub all: Vec<Because>,
    pub is_part: bool,
    /// If it is about the whole board.
    pub judged: Option<Judgement>,
    /// The first flaw of the board that is listed.
    pub from: usize,
}

/// What can have reasons.
#[derive(Clone, Copy)]
pub(crate) enum About {
    Copper(Source),
    /// By its place on the board.
    Part(u32),
    Board,
}

enum Found {
    Reasons(Vec<Because>),
    Judgement(Judgement),
}

/// Kept for the next question about the same board.
#[derive(Default)]
pub(crate) struct Before {
    board: Weak<Board>,
    known: Option<Arc<Known>>,
}

impl Why {
    pub fn is_working(&self) -> bool {
        self.work.is_some()
    }

    /// Whether there is nothing to show yet.
    pub fn is_empty(&self) -> bool {
        self.all.is_empty() && self.judged.is_none()
    }

    /// Goes on to the next flaws of the board, and from the last ones back to the first.
    pub fn turn(&mut self, by: usize) {
        let count = self.judged.as_ref().map_or(0, |j| j.flaws.len());
        self.from = if self.from + by < count { self.from + by } else { 0 };
    }
}

/// What a whole board is like.
pub(crate) fn summary(j: &Judgement) -> String {
    let count = |n: usize| match n {
        1 => "1 thing".to_owned(),
        n => format!("{n} parts, tracks and vias"),
    };
    let mut says = match (j.fine + j.open, j.flawed) {
        (0, 0) => return "There is nothing on it yet.".to_owned(),
        (_, 0) => format!("{} are fine, and none could be better.", count(j.fine)),
        (_, flawed) => format!("{} are fine, {flawed} could be better.", count(j.fine)),
    };
    if j.open > 0 {
        says += &format!(" {} can't be judged from the board alone.", j.open);
    }
    says
}

fn layer_name(board: &Board, layer: Layer) -> String {
    let own = board.layers.iter().find(|l| l.layer == layer);
    own.and_then(|l| l.user_name.clone()).unwrap_or_else(|| layer.name())
}

fn reasons(board: &Board, known: &Known, about: Source) -> Vec<Because> {
    let name = |l: Layer| layer_name(board, l);
    let of = |net| known.advisor.about(board, net, known.currents.as_ref());
    let all = match about {
        Source::Track(i) => {
            let t = &board.tracks[i as usize];
            of(t.net).map(|a| a.track(t.node, &name))
        }
        Source::Via(i) => {
            let v = &board.vias[i as usize];
            of(v.net).map(|a| a.via(v, &name))
        }
        _ => None,
    };
    let mut all = all.unwrap_or_default();
    let laid = match about {
        Source::Track(i) => board.tracks.get(i as usize).map(|t| (t.net, t.node)),
        Source::Via(i) => board.vias.get(i as usize).map(|v| (v.net, v.node)),
        _ => None,
    };
    all.extend(laid.into_iter().flat_map(|(net, node)| known.isolation.of_copper(board, net, node)));
    all
}

impl App {
    /// Begins to work out why something is as it is, if there can be a reason.
    pub(crate) fn begin_why(&self, about: About) -> Option<Why> {
        let doc = self.doc.as_ref().filter(|d| !d.is_schematic())?;
        if let About::Copper(source) = about
            && !matches!(source, Source::Track(_) | Source::Via(_))
        {
            return None;
        }
        let is_part = matches!(about, About::Part(_));
        let board = doc.board.clone();
        let is_same = self.explained.board.ptr_eq(&Arc::downgrade(&board));
        let known = self.explained.known.clone().filter(|_| is_same);
        let older = self.guide.advisor();
        let settings = self.power.settings(doc);
        let (send, work) = channel();
        let wake = self.wake.clone();
        let of = Arc::downgrade(&board);
        self.compute.pool.spawn(move || {
            let known = known.unwrap_or_else(|| {
                let rules = Rules::load(&board, &Places::new(&board));
                let advisor = Arc::new(match older {
                    Some(a) => a.again(&board, &rules),
                    None => Advisor::new(&board, &rules),
                });
                let bench = Bench::new(&board, &advisor.roles, &advisor.intent, &settings);
                let state = bench.run(Work::Most).ok();
                let currents = state.as_ref().map(|s| bench.at_pads(s));
                let isolation = ecad_isolation::Reasons::new(&board, &advisor.roles);
                Arc::new(Known { advisor, isolation, currents, watts: state.map(|s| s.watts) })
            });
            let found = match about {
                About::Copper(source) => Found::Reasons(reasons(&board, &known, source)),
                About::Part(i) => {
                    let parts = known.advisor.parts(&board, known.watts.as_deref());
                    let mut all = parts.why(i);
                    all.extend(known.isolation.of_part(&board, i));
                    Found::Reasons(all)
                }
                About::Board => {
                    let name = |l: Layer| layer_name(&board, l);
                    let currents = known.currents.as_ref();
                    Found::Judgement(known.advisor.judge(
                        &board,
                        currents,
                        known.watts.as_deref(),
                        &name,
                    ))
                }
            };
            if send.send((known, found)).is_ok() {
                wake();
            }
        });
        let (all, judged) = (Vec::new(), None);
        Some(Why { about, board: of, work: Some(work), all, is_part, judged, from: 0 })
    }

    /// Only the copper of the areas is another: what was said stays, and is worked out again.
    pub(crate) fn why_again(&mut self) {
        let Some(about) = self.asked.as_ref().and_then(|a| Some(a.why.as_ref()?.about)) else {
            return;
        };
        let new = self.begin_why(about);
        let why = self.asked.as_mut().and_then(|a| a.why.as_mut());
        if let (Some(why), Some(new)) = (why, new) {
            (why.board, why.work) = (new.board, new.work);
        }
    }

    /// Takes the reasons that were found, and closes the answer once the board is another.
    pub(crate) fn hear_why(&mut self) {
        let Some(why) = self.asked.as_mut().and_then(|a| a.why.as_mut()) else { return };
        let is_shown =
            self.doc.as_ref().is_some_and(|d| why.board.ptr_eq(&Arc::downgrade(&d.board)));
        if !is_shown {
            self.asked = None;
            return;
        }
        let Some(work) = &why.work else { return };
        match work.try_recv() {
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => why.work = None,
            Ok((known, found)) => {
                why.work = None;
                match found {
                    Found::Reasons(all) => why.all = all,
                    Found::Judgement(judged) => {
                        why.from = why.from.min(judged.flaws.len());
                        why.judged = Some(judged);
                        why.turn(0);
                    }
                }
                self.explained = Before { board: why.board.clone(), known: Some(known) };
            }
        }
    }

    /// Makes the change that would settle one of the reasons that are shown.
    pub fn settle_why(&mut self, i: usize) {
        self.hear_why();
        let why = self.asked.as_ref().and_then(|a| a.why.as_ref());
        let Some(fix) = why.and_then(|w| w.all.get(i)?.fix.clone()) else { return };
        self.stop_asking();
        if let Change::Board(f) = fix.change {
            self.change(&fix.label, |e| f(e).map(|()| None));
        }
    }

    /// Whether the reasons for what was asked about are still to come.
    pub fn is_reasoning(&self) -> bool {
        self.asked.as_ref().and_then(|a| a.why.as_ref()).is_some_and(Why::is_working)
    }

    /// Shows on the board what the reasons are about, and what a change would draw.
    pub(crate) fn why_marks(&mut self) {
        let Some(why) = self.asked.as_ref().and_then(|a| a.why.as_ref()) else { return };
        let light = self.ui.light;
        let marks = why.all.iter().flat_map(|b| {
            let ghost = b.fix.iter().flat_map(|f| &f.ghost);
            // What is new instead of what is there would lie over it.
            let own =
                b.marks.iter().filter(|m| b.fix.as_ref().is_none_or(|f| !f.ghost.contains(m)));
            own.map(|m| (m, color_of(b.verdict))).chain(ghost.map(move |m| (m, light)))
        });
        let marks: Vec<(&Mark, Color)> = marks.collect();
        let mut marks = self.lines_of(marks);
        let flaws = why.judged.iter().flat_map(|j| &j.flaws);
        marks.dots = flaws.map(|f| (self.shown_at(f.at), theme::WARNING, None)).collect();
        self.mark(marks);
    }
}

fn color_of(verdict: Verdict) -> Color {
    match verdict {
        Verdict::Flaw => theme::WARNING,
        _ => theme::QUIET,
    }
}

/// The sign before a reason. Facts have none.
pub(crate) fn sign(ui: &mut Ui, area: crate::ui::Area, verdict: Verdict) {
    use crate::icons::Icon;
    use crate::ui::{Side, text};
    let style = text(theme::BODY, color_of(verdict)).semibold();
    match verdict {
        Verdict::Fact => {}
        Verdict::Good => ui.icon(area, Icon::Check, 14.0, theme::QUIET),
        Verdict::Flaw => drop(ui.text(area, Side::Center, "!", style)),
        Verdict::Unknown => drop(ui.text(area, Side::Center, "?", style)),
    }
}
