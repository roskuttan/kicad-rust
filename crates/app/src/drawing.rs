//! Tools that make new things: wires, labels, text and marks for unused pins on a schematic. Those
//! for boards are in `sketch.rs`.

use crate::app::{App, Command};
use crate::camera::Point;
use crate::document::Document;
use crate::icons::Icon;
use crate::input::{Cursor, Key};
use crate::joins::Rewired;
use crate::line::Line;
use crate::matcher::How;
use crate::fanout::Fanout;
use crate::matching::Matching;
use crate::moving::{REST, Step};
use crate::pages::{PAGE_GRID, Pages};
use crate::parts::Held;
use crate::routing::{Laying, Ways};
use crate::sketch::Sketch;
use crate::spots::{self, On, Spot, Wish, way, way_past};
use crate::theme;
use crate::trial::{Attempt, Trial};
use crate::ui::{Area, Side, id, text};
use ecad_board::Layer;
use ecad_edit::values::quoted;
use ecad_geom::{Pt, format_mm, pt};
use ecad_schematic::{Edit, EditError, LabelKind, Others, escape_net_name, unescape};
use ecad_sexpr::NodeId;
use std::collections::HashMap;

/// How near the pointer has to come to jump to a pin, in points.
const PULL: f64 = 9.0;
/// Of a bus entry, along each axis.
const ENTRY: i32 = 2_540_000;
/// Names offered for a label.
const OFFERS: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    /// Hangs a part on the pointer.
    Part,
    Power,
    Wire,
    Bus,
    Label,
    Text,
    /// Says that a pin is not connected on purpose.
    Unused,
    Line,
    Arc,
    Rectangle,
    Circle,
    /// A filled shape with any number of corners.
    Polygon,
    BoardText,
    /// Lays tracks and vias, and drags them.
    Track,
    /// Makes tracks longer.
    Lengths,
    /// Leads all pads of a chip out.
    Fanout,
    /// The edge of the board, as a rectangle.
    Outline,
    /// An area of copper.
    Zone,
}

pub(crate) struct Drawing {
    pub tool: Tool,
    /// The part that is being placed.
    pub part: Option<Held>,
    /// What is drawn on a board.
    pub sketch: Option<Sketch>,
    /// The track that is laid or dragged.
    pub laying: Option<Laying>,
    /// Tracks that are made longer.
    pub matching: Option<Matching>,
    /// Pads that are led out.
    pub fanout: Option<Fanout>,
    /// The corners of a wire so far.
    points: Vec<Spot>,
    /// Where the pointer is, or what it has jumped to.
    at: Option<Spot>,
    wish: Wish,
    /// What a wire must not run into, from when it is begun.
    others: Option<Others>,
    /// The way that the wire goes has been chosen since the last corner.
    led: bool,
    /// The mouse button is down, and letting go puts the end down.
    pub held: bool,
    /// Something that needs words, at its place.
    pub words: Option<Words>,
    /// The tool goes away once this is done.
    pub once: bool,
    pub trial: Option<Trial>,
    /// When the effect on the nets is worked out.
    pub look_at: f64,
}

/// Words that are being typed for something at a place.
pub(crate) struct Words {
    pub at: Pt,
    /// In quarter turns, counterclockwise.
    turn: u8,
    line: Line,
    offers: Vec<String>,
    /// The offer that the arrow keys went to.
    chosen: Option<usize>,
}

/// What stays the same from one new thing to the next.
#[derive(Clone)]
pub(crate) struct Habits {
    pub label: LabelKind,
    /// The layer that was drawn on last.
    pub layer: Option<Layer>,
    /// How tracks are laid.
    pub ways: Ways,
    /// How they are made longer.
    pub longer: How,
    /// The last name that was given.
    name: String,
}

impl Default for Habits {
    fn default() -> Habits {
        let (ways, longer) = (Ways::default(), How::default());
        Habits { label: LabelKind::Local, layer: None, ways, longer, name: String::new() }
    }
}

/// A wire or bus with all its corners, and the entries where it leaves a bus.
struct NewWire {
    points: Vec<Pt>,
    is_bus: bool,
    entries: Vec<[Pt; 2]>,
}

impl Attempt for NewWire {
    fn apply(&self, e: &mut Edit) -> Result<Vec<NodeId>, EditError> {
        let mut new = e.add_wire(&self.points, self.is_bus)?;
        for [from, to] in &self.entries {
            let xy = |p: Pt| format!("{} {}", format_mm(p.x), format_mm(p.y));
            let (at, size) = (xy(*from), xy(*to - *from));
            let pen = "(stroke (width 0) (type default))";
            new.push(e.add(&format!("(bus_entry (at {at}) (size {size}) {pen})"))?);
        }
        e.tidy()?;
        Ok(new)
    }

    fn is_wired(&self) -> bool {
        true
    }

    fn judge(&self, r: Rewired) -> Rewired {
        only_named(r)
    }
}

/// Joining is what wires and labels are for. Only two nets with names of their own are worth a
/// word.
pub(crate) fn only_named(mut r: Rewired) -> Rewired {
    let named = |n: &&String| !n.starts_with("Net-(") && !n.starts_with("unconnected-(");
    r.joined.retain(|names| names.iter().filter(named).count() > 1);
    r
}

/// One thing at a place, written as in a file.
struct NewItem {
    text: String,
    /// Takes the thing that is there away first.
    instead: Option<NodeId>,
    wired: bool,
}

impl Attempt for NewItem {
    fn apply(&self, e: &mut Edit) -> Result<Vec<NodeId>, EditError> {
        if let Some(old) = self.instead {
            e.delete(&[old])?;
        }
        if self.text.is_empty() {
            return Ok(Vec::new());
        }
        let new = e.add(&self.text)?;
        if self.wired {
            e.tidy()?;
        }
        Ok(vec![new])
    }

    fn is_wired(&self) -> bool {
        self.wired
    }

    fn judge(&self, r: Rewired) -> Rewired {
        only_named(r)
    }
}

impl Drawing {
    fn new(tool: Tool) -> Drawing {
        Drawing {
            tool,
            part: None,
            sketch: None,
            laying: None,
            matching: None,
            fanout: None,
            points: Vec::new(),
            at: None,
            wish: Wish { level: true, flip: false, back: pt(0, 0) },
            others: None,
            led: false,
            held: false,
            words: None,
            once: false,
            trial: None,
            look_at: 0.0,
        }
    }

    /// A tool that draws on a board.
    pub fn sketching(tool: Tool, sketch: Sketch) -> Drawing {
        Drawing { sketch: Some(sketch), ..Drawing::new(tool) }
    }

    pub fn laying(laying: Laying) -> Drawing {
        Drawing { laying: Some(laying), ..Drawing::new(Tool::Track) }
    }

    pub fn matching(matching: Matching) -> Drawing {
        Drawing { matching: Some(matching), ..Drawing::new(Tool::Lengths) }
    }

    pub fn fanning(fanout: Fanout) -> Drawing {
        Drawing { fanout: Some(fanout), ..Drawing::new(Tool::Fanout) }
    }

    /// A tool that places this part.
    pub fn holding(tool: Tool, part: Held) -> Drawing {
        Drawing { part: Some(part), ..Drawing::new(tool) }
    }

    /// Whether something is begun and not done.
    pub fn is_busy(&self) -> bool {
        let drawn = self.sketch.as_ref().is_some_and(Sketch::is_busy)
            || self.laying.as_ref().is_some_and(|t| t.is_on);
        let laid = self.matching.as_ref().is_some_and(Matching::is_busy);
        drawn || laid || !self.points.is_empty() || self.words.is_some()
    }

    pub fn is_held(&self) -> bool {
        self.held
    }

    /// Where the words are typed.
    pub fn line(&mut self) -> Option<&mut Line> {
        self.words.as_mut().map(|w| &mut w.line)
    }

    fn is_bus(&self) -> bool {
        self.tool == Tool::Bus
    }

    /// The wire as it would be if it ended at the pointer.
    fn wire(&self) -> Option<NewWire> {
        let (first, others) = self.points.split_first()?;
        let mut entries = Vec::new();
        let mut spots = vec![*first];
        spots.extend(others);
        spots.extend(self.at);
        // A wire leaves a bus through an entry.
        let last = spots.len() - 1;
        if !self.is_bus() && last > 0 {
            for (i, other) in [(0, spots[1].at), (last, spots[last - 1].at)] {
                if spots[i].on_bus()
                    && let Some(end) = entry(spots[i].at, other)
                {
                    entries.push([spots[i].at, end]);
                    spots[i] = Spot::free(end);
                }
            }
        }
        let mut points = vec![spots[0].at];
        // The corners put down are all there already.
        points.extend(spots[1..last.max(1).min(spots.len())].iter().map(|s| s.at));
        if last > 0 {
            let (from, to) = (self.leaving(spots[last - 1]), spots[last]);
            points.extend(match &self.others {
                Some(others) => way_past(from, to, self.wish, others),
                None => way(from, to, self.wish),
            });
        }
        Some(NewWire { points, is_bus: self.is_bus(), entries })
    }

    /// The last corner. Only the start knows a way out of its own.
    fn leaving(&self, from: Spot) -> Spot {
        if self.points.len() == 1 { from } else { Spot { out: None, ..from } }
    }

    /// Lets the wire start the way in which the hand goes.
    fn lead(&mut self) {
        let (Some(from), Some(to)) = (self.points.last(), self.at) else { return };
        let d = to.at - from.at;
        if d == pt(0, 0) {
            self.led = false;
            self.wish.flip = false;
        } else if !self.led {
            self.led = true;
            self.wish.level = d.x.abs() >= d.y.abs();
        }
        self.wish.back = match self.points.as_slice() {
            [.., before, last] => before.at - last.at,
            _ => pt(0, 0),
        };
    }

    pub fn look(&mut self) -> bool {
        // What kind of label it is makes no difference here, as the trial has been made.
        let Some(what) = self.attempt(LabelKind::Local) else { return false };
        let Some(t) = self.trial.as_mut().filter(|t| t.stale) else { return false };
        t.look(&*what);
        true
    }

    /// What would be made now.
    fn attempt(&self, label: LabelKind) -> Option<Box<dyn Attempt>> {
        if let Some(w) = &self.words {
            return Some(Box::new(w.item((self.tool != Tool::Text).then_some(label))));
        }
        if let Some(part) = &self.part {
            return self.at.map(|spot| part.at(spot.at));
        }
        let wire = self.wire().filter(|w| w.points.len() > 1)?;
        Some(Box::new(wire))
    }
}

/// Where a wire goes on that leaves a bus towards `other`.
fn entry(on: Pt, other: Pt) -> Option<Pt> {
    let d = other - on;
    let way = |v: i32| if v < 0 { -ENTRY } else { ENTRY };
    (d != pt(0, 0)).then(|| on + pt(way(d.x), way(d.y)))
}

impl Words {
    /// A text without a frame or kind.
    pub fn plain(at: Pt) -> Words {
        let mut line = Line::default();
        line.tall = true;
        Words { at, turn: 0, line, offers: Vec::new(), chosen: None }
    }

    pub fn said(&self) -> &str {
        self.line.text().trim_end()
    }

    fn item(&self, kind: Option<LabelKind>) -> NewItem {
        let at = format!("{} {}", format_mm(self.at.x), format_mm(self.at.y));
        let side = if self.turn < 2 { "left" } else { "right" };
        let angle = self.turn as u32 * 90;
        let id =
            |bottom: &str| format!("(effects (font (size 1.27 1.27)) (justify {side}{bottom}))");
        let name = quoted(&escape_net_name(self.line.text().trim()));
        let text = match kind {
            _ if self.line.text().trim().is_empty() => String::new(),
            None => {
                let words = quoted(self.line.text().trim_end());
                format!("(text {words} (at {at} {angle}) {})", id(" bottom"))
            }
            Some(LabelKind::Local) => format!("(label {name} (at {at} {angle}) {})", id(" bottom")),
            Some(LabelKind::Global) => {
                format!("(global_label {name} (shape input) (at {at} {angle}) {})", id(""))
            }
            Some(LabelKind::Hierarchical) => {
                format!("(hierarchical_label {name} (shape input) (at {at} {angle}) {})", id(""))
            }
        };
        NewItem { text, instead: None, wired: kind.is_some() }
    }

    /// The names that fit what is typed.
    fn fitting(&self) -> Vec<&String> {
        let line = &self.line;
        // Nothing is typed yet as long as the proposal is picked as a whole.
        let fresh = line.picked() == (0..line.text().len());
        let typed = if fresh { String::new() } else { line.text().trim().to_lowercase() };
        let fits = |n: &&String| *n != line.text() && n.to_lowercase().contains(&typed);
        let mut all: Vec<&String> = self.offers.iter().filter(fits).collect();
        all.sort_by_key(|n| !n.to_lowercase().starts_with(&typed));
        all.truncate(OFFERS);
        all
    }
}

/// The names of labels and power nets, those used most on this sheet first.
fn names(pages: &Pages) -> Vec<String> {
    let mut count: HashMap<String, usize> = HashMap::new();
    for i in 0..pages.design.sheets.len() {
        let weight = if i == pages.sheet { 100 } else { 1 };
        for l in &pages.design.page(i).labels {
            *count.entry(unescape(&l.text)).or_default() += weight;
        }
    }
    let mut all: Vec<(String, usize)> = count.into_iter().collect();
    all.sort_by(|(a, m), (b, n)| n.cmp(m).then_with(|| a.cmp(b)));
    all.into_iter().map(|(name, _)| name).collect()
}

/// `D7` after `D6`, or `None` for a name without a number at its end.
fn next_name(name: &str) -> Option<String> {
    let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let digits = &name[stem.len()..];
    let next = digits.parse::<u64>().ok()?.checked_add(1)?;
    Some(format!("{stem}{next:0width$}", width = digits.len()))
}

/// The way a label should point at a place, in quarter turns. Those with an arrow point away from
/// the wire, the others lie along it.
fn turn_at(pages: &Pages, spot: Spot, arrow: bool) -> u8 {
    let turn = |d: Pt| match (d.x.signum(), d.y.signum()) {
        (_, -1) => 1,
        (-1, _) => 2,
        (_, 1) => 3,
        _ => 0,
    };
    let page = pages.page();
    let mut ways: Vec<u8> = Vec::new();
    for l in &page.lines {
        for (end, other) in [(l.from, l.to), (l.to, l.from)] {
            if end == spot.at {
                ways.push(turn(other - end));
            }
        }
    }
    match (ways.as_slice(), spot.out) {
        (&[way], _) if arrow => (way + 2) % 4,
        (&[way], _) => way,
        ([], Some(out)) => turn(out),
        ([], None) if spot.on == Some(On::Wire) => {
            let on = |l: &&ecad_schematic::Line| {
                l.from.x == l.to.x
                    && l.from.x == spot.at.x
                    && (l.from.y.min(l.to.y)..=l.from.y.max(l.to.y)).contains(&spot.at.y)
            };
            page.lines.iter().find(on).is_some() as u8
        }
        _ => 0,
    }
}

impl App {
    /// Takes up a tool, or puts it away if it is in use.
    pub(crate) fn take_tool(&mut self, tool: Tool) {
        if matches!(tool, Tool::Part | Tool::Power) {
            return self.choose_part(tool == Tool::Power);
        }
        if tool.is_for_boards() != !self.on_schematic() {
            return;
        }
        if tool == Tool::Track {
            return self.take_track(false);
        }
        if tool == Tool::Lengths {
            return self.take_lengths();
        }
        if tool == Tool::Fanout {
            return self.take_fanout();
        }
        let same = self.drawing.as_ref().is_some_and(|d| d.tool == tool && !d.once);
        if tool.is_for_boards() && !same {
            return self.take_sketch(tool);
        }
        self.select(Vec::new());
        self.hover(None);
        if same {
            return;
        }
        self.drag = None;
        let mut drawing = Drawing::new(tool);
        // By key, a wire starts at once if the pointer is on something it can be joined to.
        if let Some(p) = self.pointer.filter(|_| !self.over_ui()) {
            let spot = self.spot(p);
            drawing.at = Some(spot);
            if matches!(tool, Tool::Wire | Tool::Bus) && spot.joins() {
                drawing.points.push(spot);
            }
        }
        self.drawing = Some(drawing);
    }

    /// Whether a tool for boards is in use.
    pub(crate) fn sketches(&self) -> bool {
        self.drawing.as_ref().is_some_and(|d| d.sketch.is_some())
    }

    /// Lets go of the tool. Gives `false` if there was none.
    pub(crate) fn drop_tool(&mut self) -> bool {
        let had = self.drawing.take();
        if had.as_ref().is_some_and(|d| d.trial.is_some()) {
            self.changed.all();
        }
        if let Some(sketch) = had.as_ref().and_then(|d| d.sketch.as_ref()) {
            self.end_sketch(sketch);
        }
        if let Some((laying, once)) = had.as_ref().and_then(|d| Some((d.laying.as_ref()?, d.once)))
        {
            self.end_laying(laying, once);
        }
        if let Some(matching) = had.as_ref().and_then(|d| d.matching.as_ref()) {
            self.end_matching(matching);
        }
        if had.as_ref().is_some_and(|d| d.fanout.is_some()) {
            self.changed.all();
        }
        had.is_some()
    }

    /// Forgets what is begun, and keeps the tool.
    pub(crate) fn drop_begun(&mut self) {
        // What was found is for the board as it was.
        if self.fanout().is_some() {
            self.drop_tool();
        }
        let Some(d) = &mut self.drawing else { return };
        (d.points, d.words, d.held, d.led) = (Vec::new(), None, false, false);
        if let Some(s) = &mut d.sketch {
            s.clear();
            self.changed.selection = true;
            return;
        }
        if let Some(t) = &mut d.laying {
            t.clear();
            self.changed.all();
        }
        if let Some(m) = &mut d.matching {
            m.clear();
            self.changed.all();
        }
        if d.trial.take().is_some() {
            self.changed.all();
        }
        if d.once {
            self.drawing = None;
        }
    }

    /// Where the pointer is, on the grid or on something near.
    fn spot(&self, p: Point) -> Spot {
        let at = self.board_point(p);
        let near = |v: i32| crate::change::nearest(v as f64, PAGE_GRID);
        let free = Spot::free(if self.ui.input.mods.alt { at } else { pt(near(at.x), near(at.y)) });
        let reach = PULL * self.ui.scale as f64 / self.camera.scale();
        // Only a power symbol has its pin where it is held.
        let part = self.drawing.as_ref().and_then(|d| d.part.as_ref());
        if part.is_some_and(|p| !p.is_power()) {
            return Spot::free(pt(near(at.x), near(at.y)));
        }
        let Some(pages) = self.doc.as_ref().and_then(|d| d.pages.as_ref()) else { return free };
        spots::find(pages, at, reach).unwrap_or(free)
    }

    /// The pin under the pointer that a wire could be pulled from.
    fn loose_spot(&self, p: Point) -> Option<Spot> {
        let pages = self.doc.as_ref()?.pages.as_ref()?;
        let k = self.ui.scale as f64;
        // From afar, pins are too close together for this.
        if self.camera.scale() * 2.0 * PAGE_GRID < 14.0 * k {
            return None;
        }
        let reach = 0.6 * PULL * k / self.camera.scale();
        spots::find(pages, self.board_point(p), reach)
            .filter(|s| matches!(s.on, Some(On::Pin | On::SheetPin)))
    }

    /// Pulls a wire out of a pin. Gives `false` if there is none.
    pub(crate) fn pull_wire(&mut self, start: Point) -> bool {
        if self.ui.input.mods.shift {
            return false;
        }
        let Some(spot) = self.loose_spot(start) else { return false };
        self.select(Vec::new());
        let points = vec![spot];
        self.drawing = Some(Drawing { points, held: true, once: true, ..Drawing::new(Tool::Wire) });
        self.drag = None;
        true
    }

    /// Follows the pointer.
    pub(crate) fn draw_to(&mut self, p: Point) {
        if self.sketches() {
            return self.sketch_to(p);
        }
        if self.laying().is_some() {
            return self.track_to(p);
        }
        if self.matching().is_some() {
            return self.match_to(p);
        }
        if self.fanout().is_some() {
            return self.fan_to(p);
        }
        let spot = self.spot(p);
        let Some(d) = &mut self.drawing else { return };
        if d.words.is_some() || d.at == Some(spot) {
            return;
        }
        d.at = Some(spot);
        d.lead();
        self.try_drawing();
    }

    /// Shows how it will look.
    fn try_drawing(&mut self) {
        if self.sketches() {
            return self.try_sketch();
        }
        let label = self.label_kind();
        let Some(d) = &mut self.drawing else { return };
        let Some(pages) = self.doc.as_ref().and_then(|d| d.pages.as_ref()) else { return };
        let had = d.trial.is_some();
        if d.tool == Tool::Wire && !had && !d.points.is_empty() {
            d.others = self.doc.as_ref().and_then(Document::others);
        }
        if let Some(part) = d.part.as_mut().filter(|_| !had) {
            part.name(&pages.design, pages.design.sheets[pages.sheet].page);
        }
        let tried = match d.attempt(label) {
            None => {
                d.trial = None;
                if !had {
                    return;
                }
                Ok(())
            }
            Some(what) => match &mut d.trial {
                Some(t) => t.show(&*what),
                None => Trial::new(pages, &*what).map(|t| d.trial = Some(t)),
            },
        };
        d.look_at = self.now + REST;
        self.changed.all();
        if let Err(e) = tried {
            self.drop_begun();
            self.tell(format!("This cannot be drawn: {e}"), true);
        }
    }

    /// The kind of label that the tool makes. A page that is on no sheet has nothing above it.
    fn label_kind(&self) -> LabelKind {
        let above = self.doc.as_ref().and_then(|d| d.pages.as_ref()?.above()).is_some();
        match self.habits.label {
            LabelKind::Hierarchical if !above => LabelKind::Local,
            kind => kind,
        }
    }

    /// The button went down on the page.
    pub(crate) fn draw_down(&mut self, p: Point) {
        if self.sketches() {
            return self.sketch_down(p);
        }
        if self.laying().is_some() {
            return self.track_down(p);
        }
        if self.matching().is_some() {
            return self.match_down(p);
        }
        if self.fanout().is_some() {
            return self.fan_down(p);
        }
        self.draw_to(p);
        let Some(d) = &mut self.drawing else { return };
        let Some(at) = d.at else { return };
        match d.tool {
            Tool::Wire | Tool::Bus if d.points.is_empty() => {
                d.points.push(at);
                (d.held, d.led) = (true, false);
            }
            Tool::Wire | Tool::Bus => self.corner(),
            Tool::Label | Tool::Text => self.begin_words(at),
            Tool::Unused => self.mark_unused(at),
            Tool::Part | Tool::Power => self.put_part(at),
            // These are for boards, see above.
            _ => {}
        }
    }

    pub(crate) fn draw_up(&mut self) {
        if self.sketches() {
            return self.sketch_up();
        }
        if self.laying().is_some() {
            return self.track_up();
        }
        if self.matching().is_some() {
            return self.match_up();
        }
        if self.fanout().is_some() {
            return;
        }
        let Some(d) = self.drawing.as_mut().filter(|d| d.held) else { return };
        d.held = false;
        let moved = d.at.map(|s| s.at) != d.points.last().map(|s| s.at);
        if moved {
            self.corner();
        } else if d.once {
            self.drop_begun();
        }
    }

    /// Puts a corner down, or ends the wire if it has arrived somewhere.
    fn corner(&mut self) {
        let Some(d) = &mut self.drawing else { return };
        let (Some(at), Some(wire)) = (d.at, d.wire()) else { return };
        let still = d.points.last().is_some_and(|l| l.at == at.at);
        if still || at.joins() {
            return self.finish_wire();
        }
        d.points.extend(wire.points[1..].iter().skip(d.points.len() - 1).map(|p| Spot::free(*p)));
        d.led = false;
        d.wish.flip = false;
    }

    fn finish_wire(&mut self) {
        let Some(d) = &mut self.drawing else { return };
        let wire = d.wire().filter(|w| w.points.len() > 1);
        let label = if d.is_bus() { "Draw a bus" } else { "Draw a wire" };
        self.drop_begun();
        if let Some(wire) = wire {
            self.commit(label, &wire, |_| Some(Vec::new()));
        }
    }

    fn mark_unused(&mut self, at: Spot) {
        let Some(pages) = self.doc.as_ref().and_then(|d| d.pages.as_ref()) else { return };
        let old = pages.page().no_connects.iter().find(|m| m.at == at.at).map(|m| m.node);
        if old.is_none() && !matches!(at.on, Some(On::Pin | On::SheetPin)) {
            return self.tell("Click on the end of a pin".to_owned(), false);
        }
        let place = format!("{} {}", format_mm(at.at.x), format_mm(at.at.y));
        let text = if old.is_some() { String::new() } else { format!("(no_connect (at {place}))") };
        let mark = NewItem { text, instead: old, wired: false };
        self.commit("Mark a pin as unused", &mark, |_| Some(Vec::new()));
    }

    /// Asks for the words of a label or text at a place.
    fn begin_words(&mut self, at: Spot) {
        let arrow = self.label_kind() != LabelKind::Local;
        let last = self.habits.name.clone();
        let Some(d) = &mut self.drawing else { return };
        let Some(pages) = self.doc.as_ref().and_then(|d| d.pages.as_ref()) else { return };
        let is_text = d.tool == Tool::Text;
        let mut line = Line::default();
        let (mut turn, mut offers) = (0, Vec::new());
        if is_text {
            line.tall = true;
        } else {
            turn = turn_at(pages, at, arrow);
            offers = names(pages);
            // Counts on, or else takes the name of the pin.
            let of_pin = || {
                let (symbol, pin) = at.pin?;
                let page = pages.page();
                let s = &page.symbols[symbol as usize];
                let name =
                    unescape(s.place(pin as usize, page.lib(s)?.pins.get(pin as usize)?).name);
                let says = name.chars().any(char::is_alphabetic);
                says.then_some(name)
            };
            line = Line::new(next_name(&last).or_else(of_pin).unwrap_or(last));
        }
        d.words = Some(Words { at: at.at, turn, line, offers, chosen: None });
        self.try_drawing();
    }

    /// Puts down what was typed. Without words, nothing is made.
    pub(crate) fn finish_words(&mut self) {
        if self.sketches() {
            return self.finish_board_words();
        }
        let kind = self.label_kind();
        let Some(d) = &mut self.drawing else { return };
        let Some(words) = d.words.take() else { return };
        let is_text = d.tool == Tool::Text;
        self.drop_begun();
        let item = words.item((!is_text).then_some(kind));
        if item.text.is_empty() {
            return;
        }
        if !is_text {
            self.habits.name = words.line.text().trim().to_owned();
        }
        let label = if is_text { "Add a text" } else { "Add a label" };
        self.commit(label, &item, |_| Some(Vec::new()));
    }

    pub(crate) fn asks_for_words(&self) -> bool {
        self.drawing.as_ref().is_some_and(|d| d.words.is_some())
    }

    /// Turns the part on the pointer, or bends the wire the other way. Gives `false` if there is
    /// nothing to turn.
    pub(crate) fn turn_drawn(&mut self, command: Command) -> bool {
        let step = match command {
            Command::Turn => Step::Turn(1),
            Command::TurnBack => Step::Turn(-1),
            Command::Swap => Step::Flip,
            Command::Flip => Step::Over,
            _ => return false,
        };
        if self.is_laying() {
            if !self.is_dragging_copper() {
                self.route(crate::lane::Ask::Flip);
            }
            return true;
        }
        let is_plain =
            |d: &&mut Drawing| d.sketch.is_none() && d.matching.is_none() && d.fanout.is_none();
        let Some(d) = self.drawing.as_mut().filter(is_plain) else { return false };
        let bends = d.is_busy();
        match &mut d.part {
            Some(part) => part.turn(step),
            None if bends => d.wish.flip = !d.wish.flip,
            None => return false,
        }
        self.try_drawing();
        true
    }

    /// Keys that mean something else while a tool is in use. Gives `false` for all others.
    pub(crate) fn draw_key(&mut self, key: Key) -> bool {
        if self.sketches() {
            return self.sketch_key(key);
        }
        if self.laying().is_some() {
            return self.track_key(key);
        }
        if self.matching().is_some() {
            return self.match_key(key);
        }
        if self.fanout().is_some() {
            return self.fan_key(key);
        }
        let shift = self.ui.input.mods.shift;
        let Some(d) = &mut self.drawing else { return false };
        if let Some(part) = &mut d.part {
            part.turn(match key {
                Key::Letter('r') if shift => Step::Turn(-1),
                Key::Letter('r') => Step::Turn(1),
                Key::Letter('f') if shift => Step::Over,
                Key::Letter('f') => Step::Flip,
                Key::Escape => {
                    self.drop_tool();
                    return true;
                }
                _ => return false,
            });
            self.try_drawing();
            return true;
        }
        match key {
            Key::Escape if d.is_busy() => self.drop_begun(),
            Key::Escape => drop(self.drop_tool()),
            Key::Enter if d.is_busy() => self.finish_wire(),
            Key::Backspace | Key::Delete if d.is_busy() => {
                d.points.pop();
                d.led = false;
                if d.points.is_empty() {
                    self.drop_begun();
                } else {
                    d.lead();
                    self.try_drawing();
                }
            }
            Key::Letter('f') if d.is_busy() => {
                d.wish.flip = !d.wish.flip;
                self.try_drawing();
            }
            _ => return false,
        }
        true
    }

    /// Marks the place that a wire would be joined to.
    pub(crate) fn draw_mark(&mut self) {
        if self.sketches() {
            return self.sketch_mark();
        }
        if self.laying().is_some() {
            return self.track_mark();
        }
        if self.matching().is_some() {
            return self.match_mark();
        }
        if self.fanout().is_some() {
            return self.fan_mark();
        }
        let spot = match &self.drawing {
            Some(d) if d.part.is_some() => d.at.filter(Spot::joins),
            Some(d) if d.words.is_none() => d.at,
            Some(_) => None,
            None if self.drag.is_none() && self.moving.is_none() && !self.over_ui() => {
                self.pointer.and_then(|p| self.loose_spot(p))
            }
            None => None,
        };
        let Some(spot) = spot else { return };
        let k = self.ui.scale as f64;
        let [x, y] = self.camera.to_screen([spot.at.x as f64, spot.at.y as f64]);
        let r = if spot.joins() { 6.0 } else { 2.5 };
        let place = Area::new((x / k) as f32 - r, (y / k) as f32 - r, 2.0 * r, 2.0 * r);
        let fill = if spot.joins() { self.ui.light.fade(0.18) } else { self.ui.light };
        self.ui.frame(place, r, fill, self.ui.light);
    }

    /// Whether a drag from here would pull out a wire.
    pub(crate) fn draw_cursor(&self, p: Point) -> Option<Cursor> {
        let pulls = self.drawing.is_some() || self.loose_spot(p).is_some();
        pulls.then_some(Cursor::Cross)
    }

    /// What is said about the tool in the status line.
    pub(crate) fn drawing_note(&self) -> Option<String> {
        let d = self.drawing.as_ref()?;
        if d.part.is_some() {
            return self.part_note();
        }
        if d.sketch.is_some() {
            return self.sketch_note();
        }
        if d.laying.is_some() {
            return self.track_note();
        }
        if d.matching.is_some() {
            return Some(self.match_note());
        }
        if d.fanout.is_some() {
            return Some(self.fan_note());
        }
        let words = match (d.tool, d.is_busy()) {
            (Tool::Wire, false) => "Wire   Click where it starts   Esc puts the tool away",
            (Tool::Bus, false) => "Bus   Click where it starts   Esc puts the tool away",
            (Tool::Wire | Tool::Bus, true) => {
                "Click for a corner, double click ends   F bends the other way, Backspace goes back"
            }
            (Tool::Label, false) => "Label   Click on a wire or pin",
            (Tool::Label, true) => "Enter puts the label down, Tab changes its kind",
            (Tool::Text, false) => "Text   Click where it goes",
            (Tool::Text, true) => "Enter puts the text down, Shift Enter starts a new line",
            (Tool::Unused, _) => "Unused pin   Click on a pin to mark it, again to take it back",
            _ => return None,
        };
        Some(words.to_owned())
    }

    /// The small window that asks for words, next to their place.
    pub(crate) fn ask_for_words(&mut self, window: Area) {
        const ROW: f32 = 26.0;
        const LINE: f32 = 19.0;
        self.words_keys();
        let above = self.doc.as_ref().and_then(|d| d.pages.as_ref()?.above()).is_some();
        let kind = self.label_kind();
        let k = self.ui.scale as f64;
        let Some(d) = &mut self.drawing else { return };
        let is_text = matches!(d.tool, Tool::Text | Tool::BoardText);
        let Some(words) = &mut d.words else { return };
        let offers: Vec<String> = words.fitting().into_iter().cloned().collect();
        let lines = words.line.text().split('\n').count().min(8) as f32;
        let mut h = lines * LINE + 13.0 + 12.0;
        if !is_text {
            h += 30.0;
        }
        if !offers.is_empty() {
            h += offers.len() as f32 * ROW + 6.0;
        }
        let [x, y] = self.camera.to_screen([words.at.x as f64, words.at.y as f64]);
        let (x, y) = ((x / k) as f32, (y / k) as f32);
        // Next to the words, not over them.
        let gap = if words.turn == 3 { 90.0 } else { 26.0 };
        let below = y + gap;
        let top = if below + h > window.h - 50.0 { (y - 50.0 - h).max(8.0) } else { below };
        let left = (x - 20.0).clamp(8.0, (window.w - 268.0).max(8.0));
        let area = Area::new(left, top, 260.0, h);
        self.ui.panel(area);
        let mut rest = area.inset(6.0, 6.0);
        let field = rest.cut_top(lines * LINE + 13.0);
        self.ui.frame(field, theme::SMALL_RADIUS, theme::FIELD, self.ui.light.fade(0.8));
        let style = text(14.0, theme::TEXT);
        let inner = field.inset(10.0, 0.0);
        if words.line.text().is_empty() {
            let hint = if is_text { "Text" } else { "Name of the net" };
            self.ui.text(inner, Side::Left, hint, text(14.0, theme::FAINT));
        }
        self.ui.typed(id("words"), inner, &mut words.line, LINE, style);
        let mut take = None;
        if !is_text {
            let mut row = rest.cut_top(30.0);
            row.cut_top(4.0);
            let mut kinds =
                vec![(LabelKind::Local, "On this sheet"), (LabelKind::Global, "Global")];
            if above {
                kinds.push((LabelKind::Hierarchical, "Sheet above"));
            }
            let w = row.w / kinds.len() as f32;
            for (this, name) in kinds {
                let place = row.cut_left(w).inset(1.0, 0.0);
                if self.ui.button(name, place, name, this == kind) {
                    take = Some(this);
                }
            }
        }
        let mut chosen = None;
        if !offers.is_empty() {
            rest.cut_top(6.0);
            for (i, name) in offers.iter().enumerate() {
                let row = rest.cut_top(ROW);
                let r = self.ui.sense(id(("offer", i)), row);
                if r.hovered || words.chosen == Some(i) {
                    let back = if r.hovered { theme::PRESSED } else { theme::HOVER };
                    self.ui.fill(row, theme::SMALL_RADIUS, back);
                }
                let style = text(theme::BODY, theme::TEXT);
                self.ui.text(row.inset(10.0, 0.0), Side::Left, name, style);
                if r.clicked {
                    chosen = Some(name.clone());
                }
            }
        }
        let outside = self.ui.input.pressed.is_some() && !self.ui.hovers(area);
        if let Some(name) = chosen {
            words.line = Line::new(name);
            self.finish_words();
        } else if let Some(kind) = take {
            self.use_label(kind);
        } else if outside {
            self.finish_words();
        }
    }

    /// Hands what was typed to the words.
    fn words_keys(&mut self) {
        let typed = std::mem::take(&mut self.ui.input.text);
        if !self.asks_for_words() {
            self.ui.input.text = typed;
            return;
        }
        let mods = self.ui.input.mods;
        let keys = std::mem::take(&mut self.ui.input.keys);
        let mut changed = !typed.is_empty();
        if let Some(line) = self.drawing.as_mut().and_then(Drawing::line).filter(|_| changed) {
            line.insert(&typed);
        }
        for key in keys {
            let Some(d) = &mut self.drawing else { return };
            let is_text = matches!(d.tool, Tool::Text | Tool::BoardText);
            let Some(words) = &mut d.words else { return };
            let offers = words.fitting().len();
            match key {
                Key::Escape => self.drop_begun(),
                Key::Enter if mods.shift && is_text => {
                    words.line.insert("\n");
                    changed = true;
                }
                Key::Enter => {
                    if let Some(name) = words.chosen.and_then(|i| words.fitting().get(i).copied()) {
                        words.line = Line::new(name.clone());
                    }
                    self.finish_words();
                }
                Key::Tab if !is_text => self.next_label(),
                Key::Down if offers > 0 && !is_text => {
                    words.chosen = Some(words.chosen.map_or(0, |i| (i + 1).min(offers - 1)));
                }
                Key::Up if !is_text => words.chosen = words.chosen.and_then(|i| i.checked_sub(1)),
                key => changed |= words.line.key(key, mods),
            }
        }
        if changed && self.asks_for_words() {
            if let Some(words) = self.drawing.as_mut().and_then(|d| d.words.as_mut()) {
                words.chosen = None;
            }
            self.try_drawing();
        }
    }

    fn next_label(&mut self) {
        let above = self.doc.as_ref().and_then(|d| d.pages.as_ref()?.above()).is_some();
        self.use_label(match self.label_kind() {
            LabelKind::Local => LabelKind::Global,
            LabelKind::Global if above => LabelKind::Hierarchical,
            _ => LabelKind::Local,
        });
    }

    /// Makes labels of another kind from now on, also the one that is being typed.
    fn use_label(&mut self, kind: LabelKind) {
        self.habits.label = kind;
        let reach = PAGE_GRID / 10.0;
        let pages = self.doc.as_ref().and_then(|d| d.pages.as_ref());
        if let (Some(pages), Some(words)) =
            (pages, self.drawing.as_mut().and_then(|d| d.words.as_mut()))
        {
            let spot = spots::find(pages, words.at, reach).unwrap_or(Spot::free(words.at));
            words.turn = turn_at(pages, spot, kind != LabelKind::Local);
        }
        self.try_drawing();
    }

    /// The tools on the left.
    pub(crate) fn toolbox(&mut self, area: Area) {
        use crate::app::Command;
        if area.w <= 0.0 {
            return;
        }
        self.dock(area);
        let used = self.drawing.as_ref().filter(|_| !self.is_dragging_copper()).map(|d| d.tool);
        let tools = [
            (Icon::Part, Tool::Part, Command::Part, "Part"),
            (Icon::Power, Tool::Power, Command::Power, "Power"),
            (Icon::Wire, Tool::Wire, Command::Wire, "Wire"),
            (Icon::Bus, Tool::Bus, Command::Bus, "Bus"),
            (Icon::Label, Tool::Label, Command::Label, "Label"),
            (Icon::Unused, Tool::Unused, Command::Unused, "Not used"),
            (Icon::Text, Tool::Text, Command::Text, "Text"),
        ];
        let for_boards = [
            (Icon::Track, Tool::Track, Command::Track, "Track"),
            (Icon::Lengths, Tool::Lengths, Command::Lengths, "Lengths"),
            (Icon::Fanout, Tool::Fanout, Command::Fanout, "Pads out"),
            (Icon::Outline, Tool::Outline, Command::Outline, "Board edge"),
            (Icon::Zone, Tool::Zone, Command::Zone, "Filled area"),
            (Icon::Line, Tool::Line, Command::Line, "Line"),
            (Icon::Arc, Tool::Arc, Command::Arc, "Arc"),
            (Icon::Rectangle, Tool::Rectangle, Command::Rectangle, "Rectangle"),
            (Icon::Circle, Tool::Circle, Command::Circle, "Circle"),
            (Icon::Polygon, Tool::Polygon, Command::Polygon, "Polygon"),
            (Icon::Text, Tool::BoardText, Command::BoardText, "Text"),
        ];
        let tools: &[_] = if self.on_schematic() { &tools } else { &for_boards };
        let named = area.w > 60.0;
        let mut rest = area;
        rest.cut_top(4.0);
        let first = [(Icon::Pointer, used.is_none(), Command::Pointer, "Select")];
        let all = tools.iter().map(|&(icon, tool, c, word)| (icon, used == Some(tool), c, word));
        let mut pointed = None;
        for (i, (icon, lit, command, word)) in first.into_iter().chain(all).enumerate() {
            if i == 1 {
                rest.cut_top(9.0);
            }
            let place = rest.cut_top(30.0);
            let own = id(("tool", command.name()));
            let r = self.ui.sense(own, place);
            if self.ui.hovers(place) || pointed.is_none() && self.ui.focus() == Some(own) {
                pointed = Some((place, command));
            }
            let near = self.ui.glide(id(("tool lit", command.name())), r.hovered as u8 as f32);
            let (back, ink) = match lit {
                true => (self.ui.light, self.ui.light.ink()),
                false => (theme::HOVER.fade(near), theme::QUIET.mix(theme::TEXT, near)),
            };
            self.ui.fill(place, 0.0, back);
            let mut inner = place;
            self.ui.icon(inner.cut_left(40.0), icon, 18.0, ink);
            if named {
                inner.cut_right(10.0);
                let keys = self.keys_for(command);
                let faint = if lit { ink } else { theme::FAINT };
                self.ui.text(inner, Side::Right, keys, text(theme::SMALL, faint));
                let style = text(theme::BODY, if lit { ink } else { theme::TEXT });
                self.ui.text(inner, Side::Left, word, if lit { style.semibold() } else { style });
            } else if self.ui.hovers(place) {
                self.tip = Some((place, command));
            }
            if r.clicked {
                self.run(command);
            }
        }
        self.watch_tool(pointed.map(|p| p.1));
        if named && !self.show_film(rest) {
            self.tip = pointed;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_count_on() {
        assert_eq!(next_name("D7").as_deref(), Some("D8"));
        assert_eq!(next_name("A09").as_deref(), Some("A10"));
        assert_eq!(next_name("RESET"), None);
        assert_eq!(next_name(""), None);
    }
}
