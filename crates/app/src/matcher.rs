//! Finds the shapes that make a connection longer, on a thread of its own, and shows them where
//! the pointer is.

use crate::app::Wake;
use crate::beside;
use crate::lane::{blank_like, copper_net, draw};
use ecad_board::{Board, NetId};
use ecad_connect::settle_nets;
use ecad_geom::Nm;
use ecad_route::{Copper, Place, Pointer, SavedShape, Tuning};
use ecad_scene::Scene;
use ecad_sexpr::NodeId;
use ecad_tune::{Aim, Bench, Found, Goal, Known, Seen, Want};
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::mpsc::Receiver;

/// How long connections get, and in which way.
#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct How {
    pub goal: Goal,
    pub tuning: Tuning,
    /// Other tracks move aside where there is no room.
    pub pushes: bool,
}

/// Where the user points.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Pointed {
    pub at: Pointer,
    /// Only between here and the pointer, along one track.
    pub from: Option<Pointer>,
    /// It is about the connection of this track, wherever the pointer is.
    pub held: Option<NodeId>,
}

/// What the user does, in order.
#[derive(Clone, Debug)]
pub(crate) enum Ask {
    /// The pointer is here now. Of several in a row only the last one counts.
    To(Pointed),
    /// Puts down what is shown there. A shape that is there already is taken up instead.
    Click(Pointed),
    /// Takes the shape off that is there.
    TakeOff(Pointed),
    /// How to go on from now on.
    Use(How),
}

/// What to do on the board.
pub(crate) enum Change {
    Put(Found),
    /// Takes a shape off, to put it somewhere else if it is `taken_up`.
    Off {
        shape: SavedShape,
        taken_up: bool,
    },
}

/// How things are now.
#[derive(Default)]
pub(crate) struct Answer {
    /// All that has to have a certain length. Only comes with the first answer.
    pub all: Option<Vec<Want>>,
    pub shown: Option<Shown>,
    /// How long the net is that others should be like.
    pub like: Option<i64>,
    /// There was nothing to put down, or no shape to take off.
    pub refuses: bool,
}

/// A connection, and what would become of it.
pub(crate) struct Shown {
    /// It, and the other line of its pair, with the length that each would get.
    pub lines: Vec<(Want, i64)>,
    /// Whether anything says how long it should be.
    pub has_goal: bool,
    /// How many new shapes there are. If there are none, `head` is the one that the pointer is on.
    pub new: usize,
    pub is_on_shape: bool,
    /// How many shapes the connection has already.
    pub has: usize,
    /// Tracks and vias that are not where they were.
    pub hidden: Vec<Place>,
    pub head: Option<Scene>,
    /// Other things in their new places.
    pub pushed: Option<Scene>,
    /// The space and height of the shape.
    pub sizes: Option<(Nm, Nm)>,
}

pub(crate) type Lane = beside::Lane<Ask, Answer, Change>;

impl Lane {
    pub fn tune(board: Arc<Board>, how: How, wake: Wake) -> Lane {
        // A copy, so that changing the board does not have to wait for this.
        Lane::new(wake, move |asked, tell| work(Arc::unwrap_or_clone(board), how, asked, tell))
    }
}

/// Does what is asked for until there is something to change on the board. Gives that, and how
/// many things it has done.
fn work(
    mut board: Board,
    how: How,
    asked: &Receiver<Ask>,
    tell: &mut dyn FnMut(Answer, usize) -> bool,
) -> Option<(Change, usize)> {
    settle_nets(&mut board);
    let known = Known::of(&board);
    let places = known.places(&board);
    let mut bench = Bench::new(&board, &known, &places);
    if !tell(Answer { all: Some(bench.wants().to_vec()), ..Answer::default() }, 0) {
        return None;
    }
    let mut like = follow(&mut bench, how);
    let mut hand = Hand { blank: blank_like(&board), board: &board, bench, at: None, seen: None };
    let mut count = 0;
    while let Ok(first) = asked.recv() {
        let mut all = std::iter::once(first).chain(asked.try_iter()).peekable();
        let mut refuses = false;
        while let Some(ask) = all.next() {
            count += 1;
            let change = match ask {
                // The pointer has moved on since.
                Ask::To(_) if matches!(all.peek(), Some(Ask::To(_))) => continue,
                Ask::To(at) => {
                    hand.go_to(at);
                    continue;
                }
                Ask::Use(how) => {
                    like = follow(&mut hand.bench, how);
                    hand.seen = None;
                    continue;
                }
                Ask::Click(at) => hand.click(at),
                Ask::TakeOff(at) => hand.take_off(at, false),
            };
            match change {
                Some(change) => return Some((change, count)),
                None => refuses = true,
            }
        }
        if !tell(Answer { all: None, shown: hand.shown(), like, refuses }, count) {
            break;
        }
    }
    None
}

/// Goes on like this. Gives how long the net is that others should be like.
fn follow(bench: &mut Bench, how: How) -> Option<i64> {
    bench.set_goal(how.goal);
    bench.set_tuning(how.tuning);
    bench.set_pushing(how.pushes);
    match how.goal {
        Goal::Like(net) => bench.length_of(net),
        _ => None,
    }
}

struct Hand<'a> {
    board: &'a Board,
    bench: Bench<'a>,
    /// A board to draw on.
    blank: Board,
    at: Option<Pointed>,
    /// What there is to see there, once it was looked for.
    seen: Option<Option<(Place, Seen)>>,
}

impl Hand<'_> {
    fn go_to(&mut self, at: Pointed) {
        if self.at != Some(at) {
            (self.at, self.seen) = (Some(at), None);
        }
    }

    /// What is there, and what could be done with it.
    fn look(&mut self) -> Option<&(Place, Seen)> {
        if self.seen.is_none() {
            self.seen = Some(self.look_anew());
        }
        self.seen.as_ref()?.as_ref()
    }

    fn look_anew(&mut self) -> Option<(Place, Seen)> {
        let Pointed { at, from, held } = self.at?;
        let start = from.unwrap_or(at);
        let held = held.and_then(|n| self.board.tracks.iter().find(|t| t.node == n));
        let place = match held {
            Some(track) => self.bench.nearest(track.net, &start)?,
            None => self.bench.at(&start)?,
        };
        let within = from.and_then(|from| self.bench.stretch(place, [from.at, at.at]));
        let track = matches!(place, Place::Track(_)).then_some(place);
        let seen = self.bench.look(place, &Aim { at: at.at, track, within })?;
        Some((place, seen))
    }

    /// The shape that the pointer is on. There, it is about this one and not about another.
    fn shape(&mut self) -> Option<SavedShape> {
        if self.at?.held.is_some() {
            return None;
        }
        let place = self.look()?.0;
        self.bench.shape_at(place).cloned()
    }

    fn click(&mut self, at: Pointed) -> Option<Change> {
        self.go_to(at);
        self.take_off(at, true).or_else(|| Some(Change::Put(self.look()?.1.found.clone()?)))
    }

    fn take_off(&mut self, at: Pointed, taken_up: bool) -> Option<Change> {
        self.go_to(at);
        self.shape().map(|shape| Change::Off { shape, taken_up })
    }

    fn shown(&mut self) -> Option<Shown> {
        let shape = self.shape();
        let (_, Seen { lines, has_goal, found }) = self.look()?.clone();
        let own: HashSet<NetId> = lines.iter().flat_map(|l| l.0.nets.iter().copied()).collect();
        let has = lines.first().map_or(0, |l| self.bench.shapes_on(&l.0).count());
        let mut shown = Shown {
            lines,
            has_goal,
            new: 0,
            is_on_shape: shape.is_some(),
            has,
            hidden: Vec::new(),
            head: None,
            pushed: None,
            sizes: None,
        };
        if let Some(shape) = shape {
            let tracks = shape.tracks.iter().map(|&i| Copper::Track(self.board.tracks[i].clone()));
            shown.head = Some(draw(&mut self.blank, tracks.collect()));
            shown.sizes = shape.tuning.space.zip(shape.tuning.height);
            shown.lines.iter_mut().for_each(|l| l.1 = l.0.length);
        } else if let Some(Found { changes, shapes }) = found {
            let new = changes.shown().cloned();
            let (head, pushed) = new.partition(|c| own.contains(&copper_net(c)));
            shown.new = shapes.len();
            shown.hidden = changes.hidden().collect();
            shown.head = Some(draw(&mut self.blank, head));
            shown.pushed = Some(draw(&mut self.blank, pushed));
            shown.sizes = shapes.first().map(|s| (s.shaped.space, s.shaped.height));
        }
        Some(shown)
    }
}
