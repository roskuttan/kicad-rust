//! Learning by building a real board. A course looks at the design, not at the clicks: a task is
//! done once the design shows it, in whatever order and way the person got there.
//!
//! Courses are text files. After `# title` and `short:`, `minutes:` and `level:` come the tasks:
//!
//! ```text
//! ## Join the resistor and the LED
//! goal: joined Device:R*.* Device:LED.*
//! do: wire
//! lesson: led
//! What to do, in a few sentences.
//! ```
//!
//! A task with several goals can have several `do:` lines, one for each goal in the same order.
//!
//! A figure before the first task stands for the course, written as in lessons.
//!
//! All `goal:` lines of a task must hold, and of the parts of a line between ` or ` one:
//! `part PATTERN`, `joined END END` where an end is `PATTERN.PIN` or `net:NAME`, `valued PATTERN`,
//! `between PART END END` (one part leads from one end to the other), `net NAME`,
//! `apart END END` (no net has both, also of one part) and `stage NAME`. Patterns take `*` for
//! anything and `|` between choices.

use crate::figure::Figure;
use crate::on_page::{is_open_pin, short};
use crate::path::{Path, Stage, State};
use ecad_geom::Pt;
use ecad_schematic::{Design, Net, Nets, Part, unescape};
use std::collections::HashMap;
use std::sync::LazyLock;

/// What the button of a task starts.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Do {
    /// Search the parts for this.
    Place(String),
    Power(String),
    Wire,
    Value,
    Footprint,
    Update,
    Outline,
    Zone,
    /// Whatever the path says comes next.
    Next,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Goal {
    Part(String),
    Joined(String, String),
    /// A part like this has one pin at each of these.
    Between(String, String, String),
    /// These are not on one net.
    Apart(String, String),
    Valued(String),
    Net(String),
    Stage(Stage),
}

#[derive(Clone, PartialEq, Debug)]
pub struct Task {
    pub title: String,
    pub says: String,
    /// All of these must hold, each in one of several ways.
    pub goals: Vec<Vec<Goal>>,
    /// One for each goal. If there are fewer, the last one is for the others too.
    acts: Vec<Do>,
    pub lesson: Option<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Course {
    pub id: &'static str,
    pub title: String,
    pub short: String,
    pub minutes: u32,
    /// From 1.
    pub level: u32,
    /// At most 132 by 88.
    pub figure: Option<Figure>,
    pub tasks: Vec<Task>,
}

const TEXTS: &[(&str, &str)] = &[
    ("light", include_str!("../courses/en/light.md")),
    ("blinker", include_str!("../courses/en/blinker.md")),
];

static COURSES: LazyLock<Vec<Course>> =
    LazyLock::new(|| TEXTS.iter().filter_map(|(id, text)| parse(id, text).ok()).collect());

pub fn courses() -> &'static [Course] {
    &COURSES
}

pub fn course(id: &str) -> Option<&'static Course> {
    COURSES.iter().find(|c| c.id == id)
}

/// Whether `text` fits a pattern. Letters count the same in either case.
fn fits(pattern: &str, text: &str) -> bool {
    fn one(p: &[u8], t: &[u8]) -> bool {
        match (p, t) {
            ([], []) => true,
            ([b'*', rest @ ..], _) => (0..=t.len()).any(|i| one(rest, &t[i..])),
            ([a, p @ ..], [b, t @ ..]) => a.eq_ignore_ascii_case(b) && one(p, t),
            _ => false,
        }
    }
    pattern.split('|').any(|p| one(p.as_bytes(), text.as_bytes()))
}

/// What goals ask about, looked up once.
struct Facts<'a> {
    path: &'a Path,
    nets: Option<&'a Nets>,
    /// Library names and values, by reference.
    parts: HashMap<&'a str, (&'a str, &'a str)>,
}

impl<'a> Facts<'a> {
    fn new(schematic: Option<(&'a Design, &'a Nets)>, path: &'a Path) -> Facts<'a> {
        let of = |design: &'a Design| {
            let shown = design.parts.iter().filter(|p| !p.reference.starts_with('#'));
            let name = |p: &'a ecad_schematic::Part| {
                let id = design.symbol(p).lib_id.as_str();
                (p.reference.as_str(), (id, p.value.as_str()))
            };
            shown.map(name).collect()
        };
        let parts = schematic.map_or_else(HashMap::new, |(d, _)| of(d));
        Facts { path, nets: schematic.map(|s| s.1), parts }
    }

    fn holds(&self, goal: &Goal) -> bool {
        let nets = || self.nets.iter().flat_map(|n| &n.all);
        match goal {
            Goal::Part(pattern) => self.parts.values().any(|p| fits(pattern, p.0)),
            Goal::Valued(pattern) => {
                let mut own = self.parts.values().filter(|p| fits(pattern, p.0)).peekable();
                own.peek().is_some()
                    && own.all(|(id, value)| {
                        let name = id.rsplit(':').next().unwrap_or("");
                        !value.is_empty() && *value != "~" && *value != name
                    })
            }
            Goal::Net(name) => nets().any(|n| n.nodes.len() > 1 && fits(name, &short(&n.name))),
            Goal::Joined(a, b) => nets().any(|n| self.joins(n, a, b)),
            Goal::Between(part, a, b) => self.parts.iter().any(|(reference, (id, _))| {
                let [a, b] = [a, b].map(|end| self.nets_at(reference, end));
                fits(part, id) && a.iter().any(|x| b.iter().any(|y| x != y))
            }),
            Goal::Apart(a, b) => {
                !nets().any(|n| self.on(n, a).is_some() && self.on(n, b).is_some())
            }
            Goal::Stage(stage) => {
                matches!(self.path.step(*stage).state, State::Done | State::Missing)
            }
        }
    }

    /// The parts of an end that are on this net. An empty list stands for the net itself.
    fn on<'n>(&self, net: &'n Net, end: &str) -> Option<Vec<&'n str>> {
        if let Some(name) = end.strip_prefix("net:") {
            return fits(name, &short(&net.name)).then(Vec::new);
        }
        let (part, pin) = end.rsplit_once('.')?;
        let on = net.nodes.iter().filter(|n| {
            let id = self.parts.get(n.reference.as_str()).map_or("", |p| p.0);
            fits(part, id) && (fits(pin, &n.pin) || fits(pin, &unescape(&n.name)))
        });
        let found: Vec<&str> = on.map(|n| n.reference.as_str()).collect();
        (!found.is_empty()).then_some(found)
    }

    /// The nets that this part is on together with an end that is not its own.
    fn nets_at(&self, reference: &str, end: &str) -> Vec<usize> {
        let all = self.nets.map_or(&[][..], |n| &n.all).iter().enumerate();
        let others = |on: Vec<&str>| on.is_empty() || on.iter().any(|r| *r != reference);
        let is_it = |net: &Net| {
            let has_part = net.nodes.iter().any(|n| n.reference == reference);
            has_part && self.on(net, end).is_some_and(others)
        };
        all.filter(|(_, n)| is_it(n)).map(|(i, _)| i).collect()
    }

    fn joins(&self, net: &Net, a: &str, b: &str) -> bool {
        match (self.on(net, a), self.on(net, b)) {
            (Some(a), Some(b)) if a.is_empty() || b.is_empty() => true,
            // A part is not joined to itself.
            (Some(a), Some(b)) => a.iter().any(|x| b.iter().any(|y| x != y)),
            _ => false,
        }
    }
}

/// Where a wire is missing: from one pin to another on the same sheet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Gap {
    pub sheet: usize,
    pub from: Pt,
    pub to: Pt,
}

/// How long a wire to a power symbol may be, in nanometres.
const FAR: i64 = 15_000_000;

/// What the first open task asks for now.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Ask {
    pub act: Do,
    /// The wire that it is about, if both of its ends are there.
    pub gap: Option<Gap>,
    /// The sheet and the pin that a power symbol goes to.
    pub pin: Option<(usize, Pt)>,
}

/// A pin that may be an end of a wire.
struct End<'a> {
    part: &'a str,
    value: &'a str,
    is_power: bool,
    sheet: usize,
    at: Pt,
    net: Option<usize>,
    /// Something is joined to it already.
    is_used: bool,
    /// Its part has no pin left that is open.
    is_whole: bool,
    /// Connectors are wired from their first pin on.
    turn: usize,
}

/// Whether nothing is joined to the one pin on this net, not even a power symbol or a label.
fn is_bare(net: &Net) -> bool {
    is_open_pin(net).is_some() && ["Net-(", "unconnected-("].iter().any(|n| net.name.starts_with(n))
}

/// Whether a wire or another pin meets the pin of a power symbol.
fn is_joined(design: &Design, part: &Part, at: Pt) -> bool {
    let wired = design.page(part.sheet).lines.iter().any(|l| on_line([l.from, l.to], at));
    let mut others = design.parts.iter().filter(|p| p.sheet == part.sheet && !std::ptr::eq(*p, part));
    wired || others.any(|p| design.pins(p).into_iter().any(|q| q.at == at))
}

fn on_line([a, b]: [Pt; 2], p: Pt) -> bool {
    let (d, e) = (b - a, p - a);
    d.x as i64 * e.y as i64 == d.y as i64 * e.x as i64
        && (a.x.min(b.x)..=a.x.max(b.x)).contains(&p.x)
        && (a.y.min(b.y)..=a.y.max(b.y)).contains(&p.y)
}

fn ends<'a>(design: &'a Design, nets: &Nets, end: &str) -> Vec<End<'a>> {
    let name = end.strip_prefix("net:");
    let of_part = |part: &'a Part| {
        let id = design.symbol(part).lib_id.as_str();
        let (own, pin) = end.rsplit_once('.').unwrap_or((end, "*"));
        let is_power = part.reference.starts_with('#');
        let open = |n: &&Net| n.nodes.iter().any(|o| o.reference == part.reference) && is_bare(n);
        let is_whole = !nets.all.iter().any(|n| open(&n));
        let is_it = match name {
            Some(name) => is_power && fits(name, &part.value),
            None => !is_power && fits(own, id),
        };
        let pins = design.pins(part).into_iter().filter(move |_| is_it).enumerate();
        pins.filter_map(move |(i, p)| {
            let pad = design.pad(part, &p.pin.number);
            let is_named = fits(pin, &pad) || fits(pin, &unescape(&p.pin.name));
            if name.is_none() && !is_named {
                return None;
            }
            let on =
                |n: &Net| n.nodes.iter().any(|o| o.reference == part.reference && o.pin == pad);
            let net = nets.all.iter().position(on);
            Some(End {
                part: &part.reference,
                value: &part.value,
                is_power,
                sheet: part.sheet,
                at: p.at,
                net,
                is_used: !is_power && net.is_some_and(|n| !is_bare(&nets.all[n])),
                is_whole: if is_power { is_joined(design, part, p.at) } else { is_whole },
                turn: if id.starts_with("Connector") { i } else { 0 },
            })
        })
    };
    design.parts.iter().flat_map(of_part).collect()
}

impl Task {
    /// What the button starts while this goal is open.
    pub fn act(&self, goal: usize) -> &Do {
        self.acts.get(goal).or(self.acts.last()).unwrap_or(&Do::Next)
    }
}

impl Course {
    /// Whether a task is about a step that this path does not have.
    pub fn is_beside(task: &Task, path: &Path) -> bool {
        let missing =
            |g: &Goal| matches!(g, Goal::Stage(s) if path.step(*s).state == State::Missing);
        task.goals.iter().flatten().all(missing)
    }

    /// What the first open task asks for next. Once a part that it wants is there, that is a wire.
    pub fn ask(&self, design: &Design, nets: &Nets, path: &Path) -> Option<Ask> {
        let facts = Facts::new(Some((design, nets)), path);
        let goals = self.tasks.iter().flat_map(|t| t.goals.iter().enumerate().map(move |g| (t, g)));
        let is_open = |ways: &[Goal]| !ways.iter().any(|g| facts.holds(g));
        let (task, (i, ways)) = goals.into_iter().find(|(_, (_, ways))| is_open(ways))?;
        let act = task.act(i).clone();
        // One that is wired up already is not the new one.
        let is_new = |end: &End| match &act {
            Do::Place(_) => end.is_power || !end.is_whole,
            Do::Power(_) => !end.is_power || !end.is_whole,
            _ => true,
        };
        let far = |a: &End, b: &End| {
            (a.at.x as i64 - b.at.x as i64).abs() + (a.at.y as i64 - b.at.y as i64).abs()
        };
        let link = |from: &End, to: &End| {
            // Far from a power symbol, another one is better than a long wire.
            if to.is_power && to.is_whole && far(from, to) > FAR {
                let act = Do::Power(to.value.to_owned());
                return Ask { act, gap: None, pin: Some((from.sheet, from.at)) };
            }
            let gap = Gap { sheet: from.sheet, from: from.at, to: to.at };
            Ask { act: Do::Wire, gap: Some(gap), pin: None }
        };
        let of_way = |goal: &Goal| {
            if let Goal::Between(part, a, b) = goal {
                // The part that is wired already on one side comes first.
                let pins = ends(design, nets, &format!("{part}.*"));
                let [to_a, to_b] = [a, b].map(|end| ends(design, nets, end));
                let ways = pins.iter().filter(|p| !p.is_whole && !p.is_used).filter_map(|from| {
                    let is_done = !facts.nets_at(from.part, a).is_empty();
                    let has_other = !facts.nets_at(from.part, b).is_empty();
                    let is_loose = !is_done && !has_other;
                    let (near, other) = if is_done { (&to_b, &to_a) } else { (&to_a, &to_b) };
                    let fits = |e: &&End| e.part != from.part && e.sheet == from.sheet;
                    let nearest =
                        |from: &End, all: &[End]| all.iter().filter(fits).map(|e| far(from, e)).min();
                    let to = near.iter().filter(fits).min_by_key(|e| far(from, e))?;
                    // So that the wires on both sides are short, and need not cross.
                    let rest = pins.iter().filter(|p| p.part == from.part && p.at != from.at);
                    let rest = rest.filter_map(|p| nearest(p, other)).min();
                    let far = far(from, to) + rest.filter(|_| is_loose).unwrap_or(0);
                    Some((is_loose, far, link(from, to)))
                });
                return ways.min_by_key(|(is_loose, far, _)| (*is_loose, *far)).map(|w| w.2);
            }
            let Goal::Joined(a, b) = goal else { return None };
            let (from, to) = (ends(design, nets, a), ends(design, nets, b));
            let pairs = from.iter().flat_map(|a| to.iter().map(move |b| (a, b)));
            let is_joined = |a: &End, b: &End| a.net.is_some() && a.net == b.net;
            let new = pairs.filter(|(a, b)| {
                let are_two = a.part != b.part && !is_joined(a, b);
                is_new(a) && is_new(b) && a.sheet == b.sheet && are_two
            });
            let (a, b) = new.min_by_key(|(a, b)| {
                (a.is_used as u8 + b.is_used as u8, a.turn + b.turn, far(a, b))
            })?;
            Some(link(a, b))
        };
        // While a part is missing, it comes before the other ways to get there.
        let ways = if matches!(act, Do::Place(_)) { &ways[..1] } else { &ways[..] };
        if let Some(ask) = ways.iter().find_map(of_way) {
            return Some(ask);
        }
        let bare = |goal: &Goal| {
            let Goal::Joined(part, _) = goal else { return None };
            let own = ends(design, nets, part).into_iter().filter(|e| !e.is_power && !e.is_used);
            own.min_by_key(|e| e.turn).map(|e| (e.sheet, e.at))
        };
        let wants_power = matches!(act, Do::Power(_));
        let pin = ways.iter().filter(|_| wants_power).find_map(bare);
        Some(Ask { act, gap: None, pin })
    }

    /// Which tasks are done.
    pub fn done(&self, schematic: Option<(&Design, &Nets)>, path: &Path) -> Vec<bool> {
        let facts = Facts::new(schematic, path);
        let all = |t: &Task| t.goals.iter().all(|ways| ways.iter().any(|g| facts.holds(g)));
        self.tasks.iter().map(all).collect()
    }
}

fn goal(text: &str) -> Result<Goal, String> {
    let mut words = text.split_whitespace();
    let kind = words.next().unwrap_or("");
    let mut next = || words.next().map(str::to_owned).ok_or(format!("“{text}” is not whole"));
    Ok(match kind {
        "part" => Goal::Part(next()?),
        "valued" => Goal::Valued(next()?),
        "net" => Goal::Net(next()?),
        "joined" => Goal::Joined(next()?, next()?),
        "between" => Goal::Between(next()?, next()?, next()?),
        "apart" => Goal::Apart(next()?, next()?),
        "stage" => {
            let name = next()?;
            let mut all = Stage::ALL.into_iter();
            Goal::Stage(all.find(|s| s.name() == name).ok_or(format!("no stage {name}"))?)
        }
        _ => return Err(format!("“{text}” is not a goal")),
    })
}

fn act(text: &str) -> Result<Do, String> {
    let (word, rest) = text.split_once(' ').unwrap_or((text, ""));
    Ok(match word {
        "place" => Do::Place(rest.to_owned()),
        "power" => Do::Power(rest.to_owned()),
        "wire" => Do::Wire,
        "value" => Do::Value,
        "footprint" => Do::Footprint,
        "update" => Do::Update,
        "outline" => Do::Outline,
        "zone" => Do::Zone,
        "next" => Do::Next,
        _ => return Err(format!("“{text}” is nothing to do")),
    })
}

fn parse(id: &'static str, text: &str) -> Result<Course, String> {
    let (head, tasks) = text.split_once("\n## ").ok_or("no tasks")?;
    let title = head.lines().next().and_then(|l| l.strip_prefix("# ")).ok_or("no title")?;
    let line = |mark: &str| {
        let found = head.lines().find_map(|l| l.strip_prefix(mark));
        found.map(|l| l.trim().to_owned()).ok_or(format!("no {mark} line"))
    };
    let number = |mark: &str| line(mark)?.parse::<u32>().map_err(|e| e.to_string());
    let tasks = tasks.split("\n## ").map(task).collect::<Result<_, _>>()?;
    Ok(Course {
        id,
        title: title.trim().to_owned(),
        short: line("short:")?,
        minutes: number("minutes:")?,
        level: number("level:")?,
        figure: figure(head)?,
        tasks,
    })
}

fn figure(head: &str) -> Result<Option<Figure>, String> {
    let mut lines = head.lines();
    let size = lines.by_ref().find_map(|l| l.strip_prefix("```figure "));
    let drawn = lines.take_while(|l| !l.starts_with("```"));
    size.map(|size| Figure::parse(size.trim(), drawn)).transpose()
}

fn task(text: &str) -> Result<Task, String> {
    let (title, rest) = text.split_once('\n').ok_or("a task without a text")?;
    let mut task = Task {
        title: title.trim().to_owned(),
        says: String::new(),
        goals: Vec::new(),
        acts: Vec::new(),
        lesson: None,
    };
    for line in rest.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(g) = line.strip_prefix("goal:") {
            task.goals.push(g.split(" or ").map(goal).collect::<Result<_, _>>()?);
        } else if let Some(a) = line.strip_prefix("do:") {
            task.acts.push(act(a.trim())?);
        } else if let Some(l) = line.strip_prefix("lesson:") {
            task.lesson = Some(l.trim().to_owned());
        } else {
            let space = if task.says.is_empty() { "" } else { " " };
            task.says = format!("{}{space}{line}", task.says);
        }
    }
    if task.goals.is_empty() { Err(format!("“{title}” has no goal")) } else { Ok(task) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_course_can_be_read() {
        for (id, text) in TEXTS {
            let c = parse(id, text).unwrap_or_else(|e| panic!("{id}: {e}"));
            let size = c.figure.as_ref().map(|f| f.size);
            assert!(size.is_some_and(|s| s[0] <= 132.0 && s[1] <= 88.0), "{id}: {size:?}");
            for t in &c.tasks {
                assert!(t.title.chars().count() <= 44, "{id}: “{}” is long", t.title);
                assert!(t.says.chars().count() <= 300, "{id}: “{}” says a lot", t.title);
                let known = |l: &String| crate::lesson(l).is_some();
                assert!(t.lesson.as_ref().is_none_or(known), "{id}: {:?}", t.lesson);
            }
        }
    }

    #[test]
    fn patterns() {
        assert!(fits("Device:R*", "Device:R_Small") && fits("*555*", "Timer:NE555P"));
        assert!(fits("A|K", "k") && !fits("A|K", "AK") && fits("*", ""));
    }
}
