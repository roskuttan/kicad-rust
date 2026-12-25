//! Which holes are drilled in which run, and with which tool. Follows KiCad's
//! `drill_enumerator.cpp` and `gendrill_writer_base.cpp`.

use crate::{Job, copper_layers, copper_number};
use ecad_board::{Board, Drill, Layer, LayerSet, Pad, PadKind, Via, ViaKind};
use ecad_geom::{Angle, Nm, Pt, parse_mm, pt};
use ecad_sexpr::NodeId;
use std::fmt::Write;

/// How Excellon numbers are written.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Zeros {
    /// With a decimal point.
    #[default]
    Decimal,
    SuppressLeading,
    SuppressTrailing,
    Keep,
}

/// The order is that of the tools in a file.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Use {
    Via,
    BuriedVia,
    ViaBackdrill,
    Pad,
    Castellated,
    PressFit,
    Mechanical,
    PadBackdrill,
}

/// Holes that are drilled together: between the same layers and at the same stage.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Span {
    /// Where the drill enters and where it stops.
    pub start: Layer,
    pub end: Layer,
    pub kind: SpanKind,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum SpanKind {
    /// Takes copper out of a finished hole, from one side.
    Backdrill,
    Plated,
    /// Unplated holes in a file of their own.
    Bare,
    /// Plated and unplated holes in one file.
    Merged,
}

const THROUGH: (Layer, Layer) = (Layer::F_CU, Layer::B_CU);

impl Span {
    pub fn through(kind: SpanKind) -> Span {
        Span { start: Layer::F_CU, end: Layer::B_CU, kind }
    }

    /// The layers in the order of the stack, front first.
    pub fn pair(&self) -> (Layer, Layer) {
        ordered(self.start, self.end)
    }

    pub fn is_through(&self) -> bool {
        self.pair() == THROUGH && self.kind != SpanKind::Backdrill
    }

    /// What goes between the board's name and the file's ending.
    pub fn suffix(&self, board: &Board) -> String {
        match self.kind {
            SpanKind::Backdrill => format!(
                "_Backdrills_Drill_{}_{}",
                copper_number(board, self.start),
                copper_number(board, self.end)
            ),
            SpanKind::Bare => "-NPTH".to_owned(),
            SpanKind::Merged if self.is_through() => String::new(),
            _ if self.is_through() => "-PTH".to_owned(),
            _ => format!("-{}", pair_name(self.pair())),
        }
    }

    /// The value of the `.FileFunction` attribute, without the kinds of holes.
    pub fn function(&self, board: &Board) -> String {
        let plating = match self.kind {
            SpanKind::Backdrill | SpanKind::Bare => "NonPlated",
            SpanKind::Merged if self.is_through() => "MixedPlating",
            _ => "Plated",
        };
        let (top, bottom) = self.pair();
        let (top, bottom) = (copper_number(board, top), copper_number(board, bottom));
        let last = copper_number(board, Layer::B_CU);
        let depth = match self.kind {
            SpanKind::Backdrill => ",Blind",
            SpanKind::Bare => ",NPTH",
            SpanKind::Merged if self.is_through() => "",
            _ if top == 1 && bottom == last => ",PTH",
            _ if top == 1 || bottom == last => ",Blind",
            _ => ",Buried",
        };
        format!("{plating},{top},{bottom}{depth}")
    }
}

/// `front`, `back` or `in1`.
pub(crate) fn plain_name(layer: Layer) -> String {
    match layer.copper_depth() {
        Some(0) => "front".to_owned(),
        Some(31) | None => "back".to_owned(),
        Some(n) => format!("in{n}"),
    }
}

pub(crate) fn pair_name((top, bottom): (Layer, Layer)) -> String {
    format!("{}-{}", plain_name(top), plain_name(bottom))
}

fn ordered(a: Layer, b: Layer) -> (Layer, Layer) {
    if a.copper_depth() <= b.copper_depth() { (a, b) } else { (b, a) }
}

/// The item a hole belongs to.
#[derive(Clone, Copy, Debug)]
pub(crate) enum From<'a> {
    Via(&'a Via),
    /// Its part, as a place in the board's list.
    Pad {
        footprint: usize,
    },
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Hole<'a> {
    pub from: From<'a>,
    pub plated: bool,
    pub usage: Use,
    pub at: Pt,
    pub size: Pt,
    pub slot: bool,
    pub angle: Angle,
    /// How deep a backdrill goes.
    pub depth: Option<Nm>,
    /// Work on the front and on the back end of the hole.
    pub machining: [Option<Machining>; 2],
}

/// A wider hole or a cone at one end.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Machining {
    pub cone: bool,
    pub size: Nm,
    pub depth: Nm,
    pub angle: f64,
}

impl Hole<'_> {
    pub fn diameter(&self) -> Nm {
        self.size.x.min(self.size.y)
    }

    /// Where the middle of the tool starts and stops, for a slot.
    pub fn ends(&self) -> (Pt, Pt) {
        let half = (self.size.x - self.size.y).abs() / 2;
        let half = if self.size.x < self.size.y { pt(0, half) } else { pt(half, 0) };
        (self.at + (-half).rotated(self.angle), self.at + half.rotated(self.angle))
    }
}

/// Holes with the same diameter, plating and use.
#[derive(Clone, Debug)]
pub(crate) struct Tool {
    pub diameter: Nm,
    pub plated: bool,
    pub usage: Use,
    /// Its holes, as places in [`Run::holes`].
    pub holes: std::ops::Range<usize>,
    pub slots: usize,
    /// Shallowest and deepest backdrill.
    pub depth: Option<(Nm, Nm)>,
    pub machined: bool,
}

impl Tool {
    pub fn is_backdrill(&self) -> bool {
        matches!(self.usage, Use::ViaBackdrill | Use::PadBackdrill)
    }
}

/// One drill file's worth of holes.
pub(crate) struct Run<'a> {
    pub span: Span,
    pub holes: Vec<Hole<'a>>,
    pub tools: Vec<Tool>,
}

/// Every run the board has holes for. Through holes always come first.
pub(crate) fn spans(board: &Board) -> Vec<Span> {
    let enabled: LayerSet = board.layers.iter().map(|l| l.layer).collect();
    let mut found = Vec::new();
    let mut add_backdrills = |node| {
        found.extend(backdrills(board, node, enabled).map(|b| b.span));
    };
    board.vias.iter().for_each(|v| add_backdrills(v.node));
    board.footprints.iter().flat_map(|f| &f.pads).for_each(|p| add_backdrills(p.node));
    for v in &board.vias {
        let (start, end) = via_layers(v);
        if (start, end) != THROUGH {
            found.push(Span { start, end, kind: SpanKind::Plated });
        }
    }
    // KiCad orders by its layer numbers here, not by the stack.
    found.sort_by_key(|s| (s.pair(), s.kind, s.start, s.end));
    found.dedup();
    found.insert(0, Span::through(SpanKind::Plated));
    found
}

fn via_layers(via: &Via) -> (Layer, Layer) {
    if via.kind == ViaKind::Through { THROUGH } else { ordered(via.top, via.bottom) }
}

struct Backdrill {
    span: Span,
    size: Nm,
}

/// A hole can be drilled again from both sides.
fn backdrills(board: &Board, node: NodeId, enabled: LayerSet) -> impl Iterator<Item = Backdrill> {
    let doc = &board.doc;
    ["backdrill", "tertiary_drill"].into_iter().filter_map(move |name| {
        let n = doc.find(node, name)?;
        let layers = doc.find(n, "layers")?;
        let layer = |i| {
            let name = doc.text(doc.arg(layers, i)?);
            Layer::from_name(&name).filter(|&l| enabled.contains(l))
        };
        let size = parse_mm(doc.raw(doc.arg(doc.find(n, "size")?, 0)?))?;
        let span = Span { start: layer(0)?, end: layer(1)?, kind: SpanKind::Backdrill };
        (size > 0).then_some(Backdrill { span, size })
    })
}

fn machining(board: &Board, node: NodeId) -> [Option<Machining>; 2] {
    let doc = &board.doc;
    ["front_post_machining", "back_post_machining"].map(|name| {
        let n = doc.find(node, name)?;
        let value = |name| Some(doc.raw(doc.arg(doc.find(n, name)?, 0)?));
        Some(Machining {
            cone: doc.raw(doc.arg(n, 0)?) == "countersink",
            size: value("size").and_then(parse_mm).unwrap_or(0),
            depth: value("depth").and_then(parse_mm).unwrap_or(0),
            angle: value("angle").and_then(|a| a.parse().ok()).unwrap_or(0.0),
        })
    })
}

impl<'a> Run<'a> {
    pub fn new(board: &'a Board, span: Span) -> Run<'a> {
        let mut holes = Vec::new();
        if span.kind == SpanKind::Backdrill {
            holes = backdrilled(board, span);
        } else {
            if span.kind != SpanKind::Bare {
                holes.extend(vias(board, span));
            }
            if span.is_through() {
                holes.extend(pads(board, span.kind));
            }
        }
        holes.sort_by_key(|h| (!h.plated, h.diameter(), h.usage, h.at));
        let mut tools: Vec<Tool> = Vec::new();
        for (i, h) in holes.iter().enumerate() {
            let same =
                |t: &Tool| (t.diameter, t.plated, t.usage) == (h.diameter(), h.plated, h.usage);
            if !tools.last().is_some_and(same) {
                tools.push(Tool {
                    diameter: h.diameter(),
                    plated: h.plated,
                    usage: h.usage,
                    holes: i..i,
                    slots: 0,
                    depth: None,
                    machined: false,
                });
            }
            let Some(tool) = tools.last_mut() else { continue };
            tool.holes.end = i + 1;
            tool.slots += usize::from(h.slot);
            tool.machined |= h.machining.iter().any(Option::is_some) || tool.is_backdrill();
            if let Some(d) = h.depth {
                let (lo, hi) = tool.depth.unwrap_or((d, d));
                tool.depth = Some((lo.min(d), hi.max(d)));
            }
        }
        Run { span, holes, tools }
    }
}

fn vias(board: &Board, span: Span) -> impl Iterator<Item = Hole<'_>> {
    board.vias.iter().filter(move |v| v.drill > 0 && via_layers(v) == span.pair()).map(move |v| {
        let usage = if span.pair() == THROUGH { Use::Via } else { Use::BuriedVia };
        Hole {
            from: From::Via(v),
            plated: true,
            usage,
            at: v.position,
            size: pt(v.drill, v.drill),
            slot: false,
            angle: Angle::ZERO,
            depth: None,
            machining: machining(board, v.node),
        }
    })
}

fn all_pads(board: &Board) -> impl Iterator<Item = (usize, &Pad)> {
    let footprints = board.footprints.iter().enumerate();
    footprints.flat_map(|(i, f)| f.pads.iter().map(move |p| (i, p)))
}

fn pads(board: &Board, kind: SpanKind) -> impl Iterator<Item = Hole<'_>> {
    all_pads(board).filter_map(move |(footprint, p)| {
        let Drill { size, slot } = p.drill?;
        let plated = p.kind != PadKind::Mechanical;
        let wanted = match kind {
            SpanKind::Merged => true,
            SpanKind::Bare => !plated,
            _ => plated,
        };
        let usage = match pad_property(board, p) {
            _ if !plated => Use::Mechanical,
            Some("pad_prop_castellated") => Use::Castellated,
            Some("pad_prop_pressfit") => Use::PressFit,
            _ => Use::Pad,
        };
        wanted.then(|| Hole {
            from: From::Pad { footprint },
            plated,
            usage,
            at: p.position,
            size,
            slot: slot && size.x != size.y,
            angle: p.angle,
            depth: None,
            machining: machining(board, p.node),
        })
    })
}

fn backdrilled(board: &Board, span: Span) -> Vec<Hole<'_>> {
    let enabled: LayerSet = board.layers.iter().map(|l| l.layer).collect();
    let depth = drill_depth(board, span.start, span.end);
    let vias = board.vias.iter().map(|v| (v.node, From::Via(v), v.position, Angle::ZERO));
    let pads = all_pads(board)
        .map(|(footprint, pad)| (pad.node, From::Pad { footprint }, pad.position, pad.angle));
    let hole = |(node, from, at, angle)| {
        backdrills(board, node, enabled).filter(|b| b.span == span).map(move |b| Hole {
            from,
            plated: false,
            usage: if matches!(from, From::Via(_)) { Use::ViaBackdrill } else { Use::PadBackdrill },
            at,
            size: pt(b.size, b.size),
            slot: false,
            angle,
            depth: Some(depth),
            machining: [None; 2],
        })
    };
    vias.chain(pads).flat_map(hole).collect()
}

/// The word from `(property ...)`, such as `pad_prop_bga`.
pub(crate) fn pad_property<'a>(board: &'a Board, pad: &Pad) -> Option<&'a str> {
    let doc = &board.doc;
    doc.find_all(pad.node, "property").last().and_then(|n| doc.arg(n, 0)).map(|a| doc.raw(a))
}

/// From the surface where the drill enters to the middle of the layer where it stops.
fn drill_depth(board: &Board, from: Layer, to: Layer) -> Nm {
    /// KiCad's thickness for copper that has none of its own.
    const COPPER: Nm = 35_000;
    let doc = &board.doc;
    let stackup = doc.find(doc.root(), "setup").and_then(|s| doc.find(s, "stackup"));
    let mut slabs: Vec<(Option<Layer>, Vec<Nm>)> = Vec::new();
    for n in stackup.into_iter().flat_map(|s| doc.find_all(s, "layer")) {
        let layer = doc.arg(n, 0).and_then(|a| Layer::from_name(&doc.text(a)));
        if layer.is_some_and(|l| !l.is_copper()) {
            continue;
        }
        let thickness = |t| doc.arg(t, 0).and_then(|a| parse_mm(doc.raw(a)));
        let mut parts: Vec<Nm> = doc.find_all(n, "thickness").filter_map(thickness).collect();
        if parts.is_empty() && layer.is_some() {
            parts.push(COPPER);
        }
        slabs.push((layer, parts));
    }
    if from.copper_depth() > to.copper_depth() {
        slabs.reverse();
    }
    let mut total = 0;
    let mut half = false;
    for (layer, parts) in slabs {
        // KiCad stops half a layer after the last one, not in the middle of it.
        total += parts.iter().map(|p| if half { p / 2 } else { *p }).sum::<Nm>();
        if half {
            break;
        }
        half = layer == Some(to);
    }
    total
}

/// Lists all drill files with their tools and hole counts, for people to read. `ending` is
/// that of the drill files, such as `.drl` or `-drl.gbr`. `merged` tells that all through holes are
/// in one file.
pub fn report(job: &Job, ending: &str, merged: bool) -> crate::File {
    const LINE: &str = "    =============================================================\n";
    let board = job.board;
    let name = |l: Layer| {
        let def = board.layers.iter().find(|d| d.layer == l);
        def.and_then(|d| d.user_name.clone()).unwrap_or_else(|| l.name())
    };
    let file_name = |s: &Span| format!("{}{}{ending}", job.name, s.suffix(board));
    let mut out = format!(
        "Drill report for {}.kicad_pcb\nCreated on {}\n\nCopper Layer Stackup:\n{LINE}",
        job.name, job.stamp.time
    );
    for (i, l) in copper_layers(board).enumerate() {
        _ = writeln!(out, "    L{:<2}:  {:<25} {}", i + 1, name(l), plain_name(l));
    }
    out.push_str("\n\n");
    let through = if merged { SpanKind::Merged } else { SpanKind::Plated };
    for mut span in spans(board) {
        if span.is_through() {
            span.kind = through;
        }
        let run = Run::new(board, span);
        _ = writeln!(out, "Drill file '{}' contains", file_name(&span));
        let (top, bottom) = span.pair();
        let mut word = "plated";
        if span.is_through() {
            out.push_str("    plated through holes:\n");
        } else if span.kind == SpanKind::Backdrill {
            word = "backdrilled";
            let (start, end) = (name(span.start), name(span.end));
            _ = writeln!(out, "    backdrill span: '{start}' to '{end}':");
        } else {
            let outer = top == Layer::F_CU || bottom == Layer::B_CU;
            _ = writeln!(
                out,
                "    holes connecting layer pair: '{} and {}' ({} vias):",
                name(top),
                name(bottom),
                if outer { "blind" } else { "buried" }
            );
        }
        out.push_str(LINE);
        let total = summary(&mut out, &run, |t| t.plated || t.is_backdrill());
        _ = write!(out, "    Total {word} holes count {total}\n\n\n");
    }
    let bare = Span::through(if merged { SpanKind::Merged } else { SpanKind::Bare });
    if merged {
        out.push_str("Not plated through holes are merged with plated holes\n");
    } else {
        _ = writeln!(out, "Drill file '{}' contains", file_name(&bare));
    }
    _ = write!(out, "    unplated through holes:\n{LINE}");
    let total = summary(&mut out, &Run::new(board, bare), |t| !t.plated);
    _ = writeln!(out, "    Total unplated holes count {total}");
    crate::File { name: format!("{}-drill.rpt", job.name), text: out }
}

fn summary(out: &mut String, run: &Run, wanted: impl Fn(&Tool) -> bool) -> usize {
    let mut total = 0;
    for (i, t) in run.tools.iter().enumerate().filter(|(_, t)| wanted(t)) {
        let (mm, inch) = (t.diameter as f64 / 1e6, t.diameter as f64 * 0.001 / 25_400.0);
        _ = write!(out, "    T{}  {mm:.3}mm  {inch:.4}\"  ", i + 1);
        let holes = t.holes.len();
        // The brackets do not match up in KiCad either.
        _ = match (holes, t.slots) {
            (1, 0) => write!(out, "(1 hole"),
            (1, _) => write!(out, "(1 hole)  (with 1 slot"),
            (_, 0) => write!(out, "({holes} holes)"),
            (_, 1) => write!(out, "({holes} holes)  (with 1 slot"),
            (_, slots) => write!(out, "({holes} holes)  (with {slots} slots"),
        };
        out.push_str(match t.usage {
            Use::Castellated => ", castellated)\n",
            Use::PressFit => ", press-fit)\n",
            _ => ")\n",
        });
        total += holes;
    }
    out.push('\n');
    total
}

/// Holes that are drilled in one go, for people to look at.
#[derive(Clone, Debug)]
pub struct DrillRun {
    pub title: String,
    pub tools: Vec<DrillTool>,
}

/// Holes with the same diameter, plating and use.
#[derive(Clone, Debug)]
pub struct DrillTool {
    pub diameter: Nm,
    pub plated: bool,
    pub usage: &'static str,
    /// Where the middle of the tool starts and stops. Both are the same for a round hole.
    pub holes: Vec<(Pt, Pt)>,
}

/// All holes of a board. The first run has all that go through it, with copper inside or not.
pub fn drill_runs(board: &Board) -> Vec<DrillRun> {
    let name = |l: Layer| {
        let def = board.layers.iter().find(|d| d.layer == l);
        def.and_then(|d| d.user_name.clone()).unwrap_or_else(|| l.name())
    };
    let one = |mut span: Span| {
        let title = if span.is_through() {
            span.kind = SpanKind::Merged;
            "Holes through the board".to_owned()
        } else {
            let what = if span.kind == SpanKind::Backdrill { "Backdrills" } else { "Holes" };
            format!("{what} from {} to {}", name(span.start), name(span.end))
        };
        let run = Run::new(board, span);
        let tool = |t: &Tool| DrillTool {
            diameter: t.diameter,
            plated: t.plated,
            usage: match t.usage {
                Use::Via | Use::BuriedVia => "Vias",
                Use::Pad => "Pads",
                Use::Castellated => "Half holes at the edge",
                Use::PressFit => "Press-fit pads",
                Use::Mechanical => "Mounting",
                Use::ViaBackdrill => "Backdrilled vias",
                Use::PadBackdrill => "Backdrilled pads",
            },
            holes: run.holes[t.holes.clone()]
                .iter()
                .map(|h| if h.slot { h.ends() } else { (h.at, h.at) })
                .collect(),
        };
        DrillRun { title, tools: run.tools.iter().map(tool).collect() }
    };
    spans(board).into_iter().map(one).collect()
}
