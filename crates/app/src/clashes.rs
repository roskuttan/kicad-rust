//! Shows, while something moves over a board, what would be too close to it where it is now. A
//! thread of its own looks for that, so the pointer never waits for it.

use crate::app::App;
use crate::aside::Aside;
use crate::document::Document;
use crate::follow::{Followers, Way};
use crate::moving::Step;
use crate::theme::{self, Color};
use crate::ui::Area;
use ecad_board::{Board, EditError, Layer, NetId};
use ecad_drc::{Finding, Kind, Live, Severity};
use ecad_geom::{Pt, pt};
use ecad_route::Place;
use ecad_sexpr::NodeId;
use std::collections::HashSet;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

/// Rings on screen closer than this to another one are left out, in points.
const APART: f32 = 14.0;

/// Where things are, seen from where they were.
#[derive(Clone, PartialEq, Default)]
pub(crate) struct Stand {
    pub by: Pt,
    pub steps: Vec<Step>,
}

impl Stand {
    fn is_start(&self) -> bool {
        self.by == pt(0, 0) && self.steps.is_empty()
    }
}

/// What moves, and how.
pub(crate) struct Load {
    pub nodes: Vec<NodeId>,
    pub followers: Arc<Followers>,
    pub about: Pt,
    /// Copies move, and the things themselves stay.
    pub copy: bool,
}

type Found = Result<Vec<Finding<Kind>>, EditError>;

/// The thread, seen from the window. It ends when this goes away.
pub(crate) struct Clashes {
    asks: Sender<Stand>,
    news: Receiver<(Stand, Found)>,
    asked: Stand,
    /// There is no answer to that yet.
    is_open: bool,
    /// What moves. The other side of a clash is what one wants to hear of.
    own: HashSet<NodeId>,
    /// The last answer.
    found: Option<(Stand, Found)>,
    /// It has been shown, and whether the router was done with that place.
    told: Option<bool>,
    /// Where something is wrong, and whether it is an error.
    marks: Vec<(Pt, bool)>,
    /// The worst of it.
    words: Option<String>,
}

impl Clashes {
    fn new(board: Arc<Board>, load: Load, app: &App) -> Clashes {
        let (asks, asked) = channel::<Stand>();
        let (send, news) = channel();
        let (pool, wake) = (app.compute.pool.clone(), app.wake.clone());
        let own = load.nodes.iter().copied().filter(|_| !load.copy).chain(load.followers.pulled());
        let own = own.collect();
        std::thread::spawn(move || {
            let Ok(mut bench) = pool.install(|| Bench::new(board, load)) else { return };
            while let Ok(first) = asked.recv() {
                // Where the pointer was in the meantime does not matter any more.
                let stand = asked.try_iter().last().unwrap_or(first);
                let found = pool.install(|| bench.look(&stand));
                if send.send((stand, found)).is_err() {
                    break;
                }
                wake();
            }
        });
        let (asked, marks) = (Stand::default(), Vec::new());
        Clashes { asks, news, asked, is_open: false, own, found: None, told: None, marks, words: None }
    }
}

/// A copy of the board on which things are put where the pointer is.
struct Bench {
    live: Live,
    load: Load,
}

impl Bench {
    fn new(board: Arc<Board>, mut load: Load) -> Result<Bench, EditError> {
        let mut own = (*board).clone();
        // First, so that changing the board does not have to copy it.
        drop(board);
        if load.copy {
            load.nodes = own.edit("Duplicate", |e| {
                let copies = e.duplicate(&load.nodes)?;
                e.number_copies(&copies)?;
                Ok(copies)
            })?;
        }
        let live = Live::new(own, &load.nodes, &load.followers.pulled());
        Ok(Bench { live, load })
    }

    fn look(&mut self, stand: &Stand) -> Found {
        let Load { nodes, followers, about, .. } = &self.load;
        let way = Way { steps: &stand.steps, about: *about, by: stand.by };
        self.live.check(|e| {
            followers.apply(e, &way)?;
            way.apply(e, nodes)
        })
    }
}

impl App {
    /// Asks what is in the way of what moves, and takes in the answers.
    pub(crate) fn look_for_clashes(&mut self) {
        let Some(mut m) = self.moving.take() else { return };
        if let Some(doc) = self.doc.as_ref().filter(|d| !d.is_schematic()) {
            let stand = m.stand();
            if m.clashes.is_none() && !stand.is_start() {
                m.clashes = Some(Clashes::new(doc.board.clone(), m.load(), self));
            }
            if let Some(c) = m.clashes.as_mut().filter(|c| c.asked != stand) {
                c.asked = stand.clone();
                // Nothing is new where they came from.
                c.is_open = !stand.is_start();
                if stand.is_start() {
                    (c.found, c.marks, c.words) = (None, Vec::new(), None);
                } else {
                    let _ = c.asks.send(stand);
                }
            }
        }
        let heard = match &mut m.clashes {
            Some(c) => self.hear_clashes(c, m.aside.as_ref()),
            None => false,
        };
        self.moving = Some(m);
        if heard {
            self.pass(0.0);
        }
    }

    /// `aside` moves tracks out of the way, so those don't count.
    fn hear_clashes(&mut self, c: &mut Clashes, aside: Option<&Aside>) -> bool {
        loop {
            match c.news.try_recv() {
                Ok(news) => (c.found, c.told) = (Some(news), None),
                Err(TryRecvError::Empty) => break,
                // Nobody should take silence for a good sign.
                Err(TryRecvError::Disconnected) if c.words.is_none() => {
                    c.marks.clear();
                    c.is_open = false;
                    c.words = Some("What is in the way cannot be shown for this move".to_owned());
                    return true;
                }
                Err(TryRecvError::Disconnected) => break,
            }
        }
        // Only once both have looked at the same place.
        let Some((stand, found)) = &c.found else { return false };
        let answer = aside.and_then(|a| a.at(stand));
        let is_final = match (aside, answer) {
            (None, _) => true,
            (Some(_), None) => return false,
            (Some(_), Some(answer)) => answer.is_final,
        };
        if c.told == Some(is_final) {
            return false;
        }
        c.told = Some(is_final);
        c.is_open = *stand != c.asked || !is_final;
        match found {
            Ok(found) => {
                let mut found: Vec<&Finding<Kind>> = found.iter().collect();
                if let (Some(answer), Some(doc)) = (answer, &self.doc) {
                    let node = |p: Place| p.on(&doc.board).node();
                    let gone: HashSet<NodeId> =
                        answer.changes().hidden().filter_map(node).collect();
                    found.retain(|f| !f.items.iter().any(|i| gone.contains(&i.node)));
                }
                c.marks = found.iter().map(|f| (f.at, f.severity == Severity::Error)).collect();
                c.words = self.clash_words(&found, &c.own);
                if let Some(answer) = answer {
                    c.marks.extend(answer.open.iter().map(|o| (o.1, true)));
                    let words = [c.words.take(), self.open_words(&answer.open)];
                    let words: Vec<String> = words.into_iter().flatten().collect();
                    c.words = (!words.is_empty()).then(|| words.join(". "));
                }
            }
            Err(e) => {
                (c.marks, c.words) = (Vec::new(), Some(format!("This cannot be put here: {e}")))
            }
        }
        true
    }

    /// The worst thing that would be wrong, in a few words.
    fn clash_words(&self, found: &[&Finding<Kind>], own: &HashSet<NodeId>) -> Option<String> {
        let first = found.first()?;
        let doc = self.doc.as_ref()?;
        let mut names = first.items.iter().filter_map(|i| name_of(doc, i.node));
        let other = names.find(|(whole, _)| !own.contains(whole));
        let other = other.map_or_else(|| "something".to_owned(), |o| o.1);
        let sizes = first.actual.zip(first.wanted).filter(|s| s.0 > 0);
        let what = match (first.kind, sizes) {
            (Kind::CopperOutsideBoard, _) => "Outside of the board".to_owned(),
            (Kind::ItemsNotAllowed, _) => "Not allowed here".to_owned(),
            (Kind::CourtyardsOverlap, None) => format!("Overlaps {other}"),
            (Kind::PthInsideCourtyard | Kind::NpthInsideCourtyard, _) => {
                format!("A hole is under {other}")
            }
            (Kind::TracksCrossing, _) => format!("Crosses {other}"),
            (Kind::HoleToHole | Kind::HolesCoLocated, None) => format!("Same hole as {other}"),
            (_, Some((actual, wanted))) => {
                // Not more exact than anyone needs, and never as if it were enough.
                let round = |v: i32| f64::from(v / 1000 * 1000);
                let [actual, wanted] = [actual, wanted].map(|v| self.unit.length(round(v)));
                format!("{actual} from {other}, {wanted} wanted")
            }
            _ => format!("Touches {other}"),
        };
        Some(match found.len() {
            1 => what,
            n => format!("{what}, and {} more", n - 1),
        })
    }

    /// Rings around the places.
    pub(crate) fn clash_marks(&mut self) {
        let Some(c) = self.moving.as_ref().and_then(|m| m.clashes.as_ref()) else { return };
        let k = self.ui.scale as f64;
        let [w, h] = self.camera.size().map(|v| (v / k) as f32);
        let mut places: Vec<([f32; 2], bool)> = Vec::new();
        for &(at, is_error) in &c.marks {
            let [x, y] = self.camera.to_screen([at.x as f64, at.y as f64]).map(|v| (v / k) as f32);
            let is_seen = (0.0..w).contains(&x) && (0.0..h).contains(&y);
            // Errors come first.
            let is_told = |p: &([f32; 2], bool)| (p.0[0] - x).hypot(p.0[1] - y) < APART;
            if is_seen && !places.iter().any(is_told) {
                places.push(([x, y], is_error));
            }
        }
        for ([x, y], is_error) in places {
            let (r, color) = if is_error { (10.0, theme::ERROR) } else { (7.0, theme::WARNING) };
            let mut ring = |r: f32, fill, edge| {
                self.ui.frame(Area::new(x - r, y - r, 2.0 * r, 2.0 * r), r, fill, edge);
            };
            // Dark on both sides, so that it is seen on copper of any colour.
            ring(r + 1.0, Color::CLEAR, theme::INK);
            ring(r, theme::INK.fade(0.35), color);
            ring(r - 1.0, Color::CLEAR, color);
            ring(r - 2.0, Color::CLEAR, color);
            ring(r - 3.0, Color::CLEAR, theme::INK);
        }
    }

    pub(crate) fn clash_warning(&self) -> Option<String> {
        self.moving.as_ref()?.clashes.as_ref()?.words.clone()
    }

    /// Where what moves would be too close to something, the worst first.
    pub fn clashes(&self) -> impl Iterator<Item = Pt> {
        let clashes = self.moving.as_ref().and_then(|m| m.clashes.as_ref());
        clashes.into_iter().flat_map(|c| c.marks.iter().map(|m| m.0))
    }

    /// Whether the answer for the place where things are now is still to come.
    pub fn is_looking_for_clashes(&self) -> bool {
        self.moving.as_ref().and_then(|m| m.clashes.as_ref()).is_some_and(|c| c.is_open)
    }
}

/// What people call something on a board: `C5.2`, `a track of GND`. With the part it belongs to,
/// or else itself.
fn name_of(doc: &Document, node: NodeId) -> Option<(NodeId, String)> {
    let board = &doc.board;
    for f in &board.footprints {
        let name = || match f.reference() {
            "" => "a part".to_owned(),
            name => name.to_owned(),
        };
        if f.node == node {
            return Some((f.node, name()));
        }
        if let Some(p) = f.pads.iter().find(|p| p.node == node) {
            let pad = if p.number.is_empty() { name() } else { format!("{}.{}", name(), p.number) };
            return Some((f.node, pad));
        }
        if f.shapes.iter().any(|s| s.node == node && s.layers.contains(Layer::EDGE)) {
            return Some((f.node, "the edge".to_owned()));
        }
    }
    let of = |what: &str, net: NetId| match doc.net_name(net) {
        "" => what.to_owned(),
        net => format!("{what} of {net}"),
    };
    let track = board.tracks.iter().find(|t| t.node == node).map(|t| of("a track", t.net));
    let via = || board.vias.iter().find(|v| v.node == node).map(|v| of("a via", v.net));
    let edge = || {
        let shape = board.shapes.iter().find(|s| s.node == node)?;
        let is_edge = shape.layers.contains(Layer::EDGE);
        Some(if is_edge { "the edge" } else { "a drawing" }.to_owned())
    };
    Some((node, track.or_else(via).or_else(edge)?))
}
