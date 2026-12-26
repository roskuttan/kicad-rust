//! How far a project is on its way from an idea to files for the manufacturer.

use crate::on_board::{joined, placement};
use crate::on_page::{open_points, without_footprint};
use crate::tip::{Level, Tip};
use ecad_board::{Board, NetId};
use ecad_schematic::{Audience, Component, Design, Nets, natural_order};
use ecad_update::links;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub enum Stage {
    Schematic,
    /// Every part has a footprint and is on the board.
    Parts,
    Placement,
    Tracks,
    Check,
    Make,
}

impl Stage {
    pub const ALL: [Stage; 6] = [
        Stage::Schematic,
        Stage::Parts,
        Stage::Placement,
        Stage::Tracks,
        Stage::Check,
        Stage::Make,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Stage::Schematic => "Schematic",
            Stage::Parts => "Parts",
            Stage::Placement => "Place",
            Stage::Tracks => "Route",
            Stage::Check => "Check",
            Stage::Make => "Make",
        }
    }

    /// The lesson that says what this step is about.
    pub fn lesson(self) -> &'static str {
        match self {
            Stage::Schematic => "schematic",
            Stage::Parts => "footprint",
            Stage::Placement => "placement",
            Stage::Tracks => "tracks",
            Stage::Check => "checks",
            Stage::Make => "files",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum State {
    /// The project has no file for it, such as a board without a schematic.
    Missing,
    /// Something before it comes first.
    Ahead,
    Open,
    Done,
}

#[derive(Clone, Debug)]
pub struct Step {
    pub stage: Stage,
    pub state: State,
    /// How much of it is done, in pins, parts or connections.
    pub done: usize,
    pub total: usize,
    /// What is open, the most important first.
    pub tips: Vec<Tip>,
}

impl Step {
    fn new(stage: Stage, state: State) -> Step {
        Step { stage, state, done: 0, total: 0, tips: Vec::new() }
    }

    /// How many things are wrong, rather than only open.
    pub fn problems(&self) -> usize {
        self.tips.iter().filter(|t| t.level == Level::Problem).count()
    }

    fn settle(&mut self) {
        if self.state == State::Open
            && self.total > 0
            && self.done == self.total
            && self.problems() == 0
        {
            self.state = State::Done;
        }
    }

    /// The state in a few words, such as `4 pins open`.
    pub fn note(&self) -> String {
        let left = self.total - self.done;
        let of = |n: usize, one: &str, many: &str| match n {
            1 => format!("1 {one}"),
            n => format!("{n} {many}"),
        };
        match (self.state, self.stage) {
            (State::Ahead | State::Done, Stage::Check) if left > 0 => format!("{left} to look at"),
            (State::Missing | State::Ahead, _) => String::new(),
            // It holds nothing up, but there is something to read.
            (State::Done, _) if !self.tips.is_empty() => of(self.tips.len(), "tip", "tips"),
            (State::Done, Stage::Schematic) => "complete".to_owned(),
            (State::Done, Stage::Parts) => "all on the board".to_owned(),
            (State::Done, Stage::Placement) => "all in place".to_owned(),
            (State::Done, Stage::Tracks) => "all connected".to_owned(),
            (State::Done, Stage::Check) => "nothing found".to_owned(),
            (State::Done, Stage::Make) => "files ready".to_owned(),
            (State::Open, Stage::Schematic) if self.total == 0 => "empty".to_owned(),
            (State::Open, Stage::Schematic) if left > 0 => of(left, "pin open", "pins open"),
            (State::Open, Stage::Tracks) => format!("{left} to connect"),
            (State::Open, Stage::Parts | Stage::Placement) if left > 0 => {
                format!("{left} to go")
            }
            (State::Open, Stage::Check) if left > 0 => of(left, "mistake", "mistakes"),
            (State::Open, _) if self.problems() > 0 => of(self.problems(), "problem", "problems"),
            (State::Open, Stage::Check) => "not run yet".to_owned(),
            (State::Open, _) => String::new(),
        }
    }
}

/// What a person would do next.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    PlacePart,
    /// Look at this tip of the step, and fix it if it can be fixed with a click.
    Tip(usize),
    UpdateBoard,
    PlaceAll,
    RouteAll,
    Check,
    Make,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Next {
    pub stage: Stage,
    pub title: String,
    pub says: String,
    pub lesson: Option<&'static str>,
    pub act: Act,
}

#[derive(Clone, Debug)]
pub struct Path {
    /// One for each of [`Stage::ALL`].
    pub steps: Vec<Step>,
}

impl Path {
    /// Looks at a project. Either half may be missing.
    pub fn of(schematic: Option<(&Design, &Nets)>, board: Option<&Board>) -> Path {
        let components = schematic.map(|(d, n)| d.components(n, Audience::Board));
        let first = schematic.map_or(Step::new(Stage::Schematic, State::Missing), on_page);
        let parts = match (schematic, &components) {
            (Some((design, _)), Some(c)) => parts(design, c, board),
            _ => Step::new(Stage::Parts, State::Missing),
        };
        let on_board = board.is_some_and(|b| !b.footprints.is_empty());
        let later = if on_board { State::Open } else { State::Ahead };
        let mut place = Step::new(Stage::Placement, later);
        let mut tracks = Step::new(Stage::Tracks, later);
        if let Some(board) = board.filter(|_| on_board) {
            let p = placement(board);
            (place.done, place.total, place.tips) = (p.done, p.total, p.tips);
            let j = joined(board);
            (tracks.done, tracks.total) = (j.done, j.total);
            // A board of holes and logos needs neither.
            for s in [&mut place, &mut tracks] {
                s.settle();
                if s.total == 0 && s.tips.is_empty() {
                    s.state = State::Done;
                }
            }
        }
        let mut steps = vec![first, parts, place, tracks];
        let ready =
            on_board && steps.iter().all(|s| matches!(s.state, State::Done | State::Missing));
        let check = Step::new(Stage::Check, if ready { State::Open } else { State::Ahead });
        steps.extend([check, Step::new(Stage::Make, State::Ahead)]);
        Path { steps }
    }

    /// Takes in what a full check of the board has found: one tip for each kind, and how many
    /// places there are to look at, or only those of mistakes if there are any.
    pub fn checked(mut self, found: Vec<Tip>, places: usize) -> Path {
        let ready = self.steps[Stage::Check as usize].state != State::Ahead;
        let check = &mut self.steps[Stage::Check as usize];
        (check.tips, check.total) = (found, places);
        check.state = match (check.problems(), ready) {
            (1.., _) => State::Open,
            (0, true) => State::Done,
            (0, false) => State::Ahead,
        };
        let make = if check.state == State::Done { State::Open } else { State::Ahead };
        self.steps[Stage::Make as usize].state = make;
        self
    }

    /// For a program that cannot check boards: that step is left out.
    pub fn unchecked(mut self) -> Path {
        let ready = self.steps[Stage::Check as usize].state != State::Ahead;
        self.steps[Stage::Check as usize].state = State::Missing;
        if ready {
            self.steps[Stage::Make as usize].state = State::Open;
        }
        self
    }

    /// Takes in advice about a step. It never holds anything up.
    pub fn advised(mut self, stage: Stage, mut tips: Vec<Tip>) -> Path {
        for tip in &mut tips {
            tip.lesson = tip.lesson.filter(|l| crate::lesson(l).is_some());
        }
        self.steps[stage as usize].tips.extend(tips);
        self
    }

    /// The files for the manufacturer were written, and nothing was changed since.
    pub fn made(mut self) -> Path {
        self.steps[Stage::Make as usize].state = State::Done;
        self
    }

    pub fn step(&self, stage: Stage) -> &Step {
        &self.steps[stage as usize]
    }

    /// The first step that is not done. `None` once the files are there.
    pub fn stage(&self) -> Option<Stage> {
        self.steps.iter().find(|s| s.state == State::Open).map(|s| s.stage)
    }

    pub fn next(&self) -> Option<Next> {
        self.next_in(self.stage()?)
    }

    /// What comes next in this step, if it is open.
    pub fn next_in(&self, stage: Stage) -> Option<Next> {
        let step = Some(self.step(stage)).filter(|s| s.state == State::Open)?;
        let next = |title: &str, says: &str, act| {
            let (title, says) = (title.to_owned(), says.to_owned());
            Some(Next { stage, title, says, lesson: Some(stage.lesson()), act })
        };
        let first = step.tips.iter().position(|t| t.level == Level::Problem);
        if let Some(i) = first {
            let t = &step.tips[i];
            let act = match t.key {
                "not-on-board" | "behind" => Act::UpdateBoard,
                "outside" if t.nodes.len() > 1 => Act::PlaceAll,
                _ => Act::Tip(i),
            };
            let (title, says) = (t.title.clone(), t.says.clone());
            return Some(Next { stage, title, says, lesson: t.lesson, act });
        }
        match stage {
            Stage::Schematic => next(
                "Place the first part",
                "A schematic says which parts there are and what is connected to what. Search for \
                 a part, such as LED or USB, and click where it should go.",
                Act::PlacePart,
            ),
            Stage::Tracks => next(
                "Connect the pads with tracks",
                "Thin lines show which pads still belong together. Copper has to join them, on the \
                 front, on the back, or on both with vias in between.",
                Act::RouteAll,
            ),
            Stage::Check => next(
                "Check the whole board",
                "This looks for everything that a manufacturer would send back, such as copper \
                 that is too close to other copper.",
                Act::Check,
            ),
            Stage::Make => next(
                "Get the files for the manufacturer",
                "One folder with everything that a board house asks for: copper, holes, mask, \
                 silkscreen and where the parts go.",
                Act::Make,
            ),
            Stage::Parts | Stage::Placement => None,
        }
    }
}

fn on_page((design, nets): (&Design, &Nets)) -> Step {
    let mut step = Step::new(Stage::Schematic, State::Open);
    step.total = nets.all.iter().map(|n| n.nodes.len()).sum();
    step.tips = open_points(design, nets);
    let open = nets.all.iter().filter(|n| crate::is_open_pin(n).is_some()).count();
    step.done = step.total - open;
    step.settle();
    step
}

fn parts(design: &Design, components: &[Component], board: Option<&Board>) -> Step {
    if components.is_empty() {
        return Step::new(Stage::Parts, State::Ahead);
    }
    let mut step = Step::new(Stage::Parts, State::Open);
    step.total = components.len();
    let links = board.map_or(Vec::new(), |b| links(b, components));
    let there: HashSet<usize> = links.iter().map(|l| l.component).collect();
    // Those that are never fitted may well have no place on the board.
    let is_missing = |&i: &usize| {
        !there.contains(&i) && !(components[i].dnp && components[i].footprint.is_empty())
    };
    let missing: Vec<usize> = (0..components.len()).filter(is_missing).collect();
    step.done = step.total - missing.len();
    step.tips = without_footprint(design, missing.iter().map(|&i| &components[i]));
    step.tips.extend(crate::room::tips(design, components));
    let ready: Vec<&Component> =
        missing.iter().map(|&i| &components[i]).filter(|c| !c.footprint.is_empty()).collect();
    let says = "Updating the board puts them beside it, with their connections. It also takes \
                over every other change from the schematic.";
    if !ready.is_empty() {
        let title = match ready.as_slice() {
            [one] => format!("{} is not on the board yet", one.reference),
            all if all.len() == components.len() => "Bring the parts to the board".to_owned(),
            all => format!("{} parts are not on the board yet", all.len()),
        };
        let tip = Tip::new("not-on-board", Level::Problem, title).says(says).lesson("update");
        step.tips.push(tip);
    } else if let Some(tip) = board.and_then(|b| behind(b, components, &links)) {
        step.tips.push(tip);
    }
    step.settle();
    step
}

/// Whether pads are joined in another way than in the schematic. Names do not count, as they
/// change without anyone meaning it.
fn behind(board: &Board, components: &[Component], links: &[ecad_update::Link]) -> Option<Tip> {
    let footprints: HashMap<_, _> = board.footprints.iter().map(|f| (f.node, f)).collect();
    let (mut to_board, mut to_page) = (HashMap::new(), HashMap::new());
    let mut wrong: Vec<&str> = Vec::new();
    for l in links {
        let (c, Some(f)) = (&components[l.component], footprints.get(&l.footprint)) else {
            continue;
        };
        let mut differs = false;
        for t in &c.terminals {
            let is_alone = t.net.starts_with("unconnected-(");
            let own = f.pads.iter().filter(|p| p.number == t.number).map(|p| p.net);
            for net in own.filter(|n| !(is_alone && *n == NetId::NONE)) {
                let there = *to_board.entry(t.net.as_str()).or_insert(net);
                let back = *to_page.entry(net).or_insert(t.net.as_str());
                differs |= there != net || back != t.net;
            }
        }
        if differs {
            wrong.push(&c.reference);
        }
    }
    wrong.sort_by(|a, b| natural_order(a, b));
    wrong.dedup();
    let who = match wrong.as_slice() {
        [] => return None,
        [one] => format!("{one} is"),
        [a, b] => format!("{a} and {b} are"),
        [a, rest @ ..] => format!("{a} and {} others are", rest.len()),
    };
    let says = format!("{who} connected in another way in the schematic. Updating brings it over.");
    let tip = Tip::new("behind", Level::Problem, "The board is behind the schematic");
    Some(tip.says(says).lesson("update"))
}
