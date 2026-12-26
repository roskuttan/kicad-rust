//! Room between the pins of a part that are nearer to each other than their circuits may be.
//!
//! Where only a little is missing, the pads get smaller. Where the way through the air is long enough and
//! only that along the surface is not, a slot between the pins makes it longer.

use crate::circuits::{apart, pad_shapes};
use crate::{Circuits, Gaps, Kind, SLOT, gaps};
use ecad_board::{Board, EditError, Footprint, NetId, Pad, PadKind, PadShape, PadStack};
use ecad_geom::{Angle, MM, Nm, Pt, Rect, Vec2, format_mm};
use ecad_poly::Segment;
use ecad_sexpr::{Doc, NodeId, Style};
use ecad_shape::Shape;

/// Pads lose at most this much of their width.
const TRIM: Nm = MM * 3 / 10;
/// What stays of the copper around a hole at least.
const RING: Nm = MM * 2 / 5;
/// On top of what a gap takes, as coordinates are rounded.
const SPARE: Nm = MM / 50;
/// Factories mill this width as well as the narrowest one, and a little less still counts.
const WIDE: Nm = MM * 6 / 5;
/// Between a slot and the copper beside it, and between two slots.
const EDGE: Nm = MM / 2;
const STEP: f64 = MM as f64 / 2.0;
/// Longer ones make a board weak.
const LONGEST: f64 = 25.0 * MM as f64;

/// What was changed at a part.
#[derive(Clone, PartialEq, Debug)]
pub struct Room {
    pub reference: String,
    pub text: String,
}

/// Makes room at all parts whose own pins are too close. To be called before the parts get their places.
pub fn make_room(board: &mut Board, circuits: &Circuits) -> Result<Vec<Room>, EditError> {
    let mut out = Vec::new();
    let parts: Vec<NodeId> = board.footprints.iter().map(|f| f.node).collect();
    for node in parts {
        let Some(f) = board.footprints.iter().find(|f| f.node == node) else { continue };
        let reference = f.reference().to_owned();
        let (by, pads) = trims(f, circuits);
        if !pads.is_empty() {
            board.edit("Isolation", |e| {
                pads.iter().try_for_each(|&(pad, size)| {
                    e.change(pad, |doc| {
                        let Some(at) = doc.find(pad, "size") else { return };
                        for (k, v) in [size.x, size.y].into_iter().enumerate() {
                            if let Some(a) = doc.arg(at, k) {
                                doc.set_atom(a, &format_mm(v));
                            }
                        }
                    })
                })
            })?;
            let text = format!("The pads of {reference} are {} mm smaller, so that they are far enough apart", format_mm(by));
            out.push(Room { reference: reference.clone(), text });
        }
        let gaps = gaps(board, circuits);
        let Some(f) = board.footprints.iter().find(|f| f.node == node) else { continue };
        let slots = slots(board, f, circuits, &gaps).unwrap_or_default();
        if slots.is_empty() {
            continue;
        }
        let texts: Vec<String> = slots.iter().map(|s| s.text(f)).collect();
        board.edit("Isolation", |e| {
            e.change(node, |doc| {
                for text in &texts {
                    if let Ok(pad) = doc.new_from_text(text) {
                        doc.append(node, pad);
                    }
                }
            })
        })?;
        let sizes: Vec<String> = slots.iter().map(|s| format!("{:.1} mm", s.length() / f64::from(MM))).collect();
        let (count, what) = if slots.len() == 1 { ("A slot", "makes") } else { ("Slots", "make") };
        let text = format!("{count} of {} between the pins of {reference} {what} the way along the surface long enough", sizes.join(" and "));
        out.push(Room { reference, text });
    }
    Ok(out)
}

/// Pairs of pads of a part that need more than they have, with both.
fn tight(f: &Footprint, circuits: &Circuits) -> Vec<([u32; 2], Nm, crate::Need)> {
    let has_net = |i: &u32| f.pads[*i as usize].net != NetId::NONE;
    let pads: Vec<u32> = (0..f.pads.len() as u32).filter(has_net).collect();
    let mut out = Vec::new();
    for (k, &i) in pads.iter().enumerate() {
        for &j in &pads[k + 1..] {
            let Some(need) = circuits.need(f.pads[i as usize].net, f.pads[j as usize].net) else { continue };
            let own = apart(f, &[vec![i], vec![j]]);
            if own < need.creepage + SPARE {
                out.push(([i, j], own, need));
            }
        }
    }
    out
}

/// By how much pads get smaller, and their new sizes. All pads alike stay alike.
fn trims(f: &Footprint, circuits: &Circuits) -> (Nm, Vec<(NodeId, Pt)>) {
    let tight = tight(f, circuits);
    let is_little = |t: &&([u32; 2], Nm, crate::Need)| t.1 < t.2.creepage && t.2.creepage + SPARE - t.1 <= TRIM;
    let Some(by) = tight.iter().filter(is_little).map(|t| t.2.creepage + SPARE - t.1).max() else { return (0, Vec::new()) };
    // To hundredths of a millimetre.
    let by = (by + MM / 100 - 1) / (MM / 100) * (MM / 100);
    let sizes: Vec<Pt> = tight.iter().filter(is_little).flat_map(|t| t.0).filter_map(|i| size(&f.pads[i as usize])).collect();
    let mut out = Vec::new();
    for p in &f.pads {
        let Some(old) = size(p).filter(|s| sizes.contains(s)) else { continue };
        let new = old - Pt { x: by, y: by };
        let hole = p.drill.map_or(Pt { x: Nm::MAX / 2, y: 0 }, |d| d.size);
        if new.x - hole.x < 2 * RING || new.y - hole.y < 2 * RING {
            return (0, Vec::new());
        }
        out.push((p.node, new));
    }
    (by, out)
}

/// The size of a pad with a hole and a plain shape.
fn size(p: &Pad) -> Option<Pt> {
    let PadStack::Same(copper) = &p.stack else { return None };
    let is_plain = matches!(copper.shape, PadShape::Circle | PadShape::Rect | PadShape::Oval | PadShape::RoundRect { .. });
    (is_plain && p.drill.is_some() && p.kind == PadKind::ThroughHole).then_some(copper.size)
}

/// A slot, as the line that its middle takes.
#[derive(Clone, Copy, Debug)]
struct Slot {
    ends: [Vec2; 2],
    width: Nm,
}

impl Slot {
    fn length(&self) -> f64 {
        (self.ends[1] - self.ends[0]).length() + f64::from(self.width)
    }

    fn way(&self) -> Vec2 {
        let way = self.ends[1] - self.ends[0];
        way.scaled(1.0 / way.length().max(1.0))
    }

    fn shape(&self) -> Shape {
        let [a, b] = self.ends.map(Vec2::round);
        Shape::Track { line: Segment { a, b }, width: self.width }
    }

    /// As a hole of a footprint, so that it moves along with it.
    fn text(&self, f: &Footprint) -> String {
        let middle = (self.ends[0] + self.ends[1]).scaled(0.5).round();
        let at = f.transform.invert(middle);
        let way = self.way();
        let angle = Angle((-way.y).atan2(way.x).to_degrees().rem_euclid(180.0));
        let (long, wide) = (format_mm((self.length() / 1e4).round() as Nm * 10_000), format_mm(self.width));
        format!(
            "(pad \"\" np_thru_hole oval (at {} {} {:.2}) (size {long} {wide}) (drill oval {long} {wide}) (layers \"*.Cu\" \"*.Mask\"))",
            format_mm(at.x), format_mm(at.y), angle.0
        )
    }
}

/// The slots that a part needs, `None` if they do not fit or do not help.
fn slots(board: &Board, f: &Footprint, circuits: &Circuits, gaps: &Gaps) -> Option<Vec<Slot>> {
    let mut tight = tight(f, circuits);
    tight.retain(|t| t.2.kind != Kind::Lines && t.1 < t.2.creepage);
    let has_room = |t: &([u32; 2], Nm, crate::Need)| t.1 >= t.2.clearance.max(SLOT + 2 * EDGE);
    if tight.is_empty() || !tight.iter().all(has_room) {
        return None;
    }
    let width = tight.iter().map(|t| t.1 - 2 * EDGE).min()?.min(WIDE);
    let node = |i: u32| f.pads[i as usize].number.clone();
    let mut slots: Vec<Slot> = Vec::new();
    for _ in 0..200 {
        let left = short_ways(board, f, gaps, &slots)?;
        let Some((ends, path)) = left.first() else { return Some(slots) };
        let find = |n: &NodeId| tight.iter().find(|t| t.0.iter().all(|&i| ends.contains(&node(i))) && *n == f.node);
        let &([i, j], ..) = find(&f.node)?;
        let (from, to) = nearest(f, i, j);
        let is_across = |s: &&mut Slot| crosses([from, to], s.ends);
        if let Some(s) = slots.iter_mut().find(is_across) {
            // The way goes around one of the ends, so that one moves out.
            let bend = path.get(1..path.len().saturating_sub(1)).filter(|b| !b.is_empty()).map(|b| b[b.len() / 2].vec())?;
            let way = s.way();
            let is_last = (bend - s.ends[0]).length() > (bend - s.ends[1]).length();
            if is_last { s.ends[1] = s.ends[1] + way.scaled(STEP) } else { s.ends[0] = s.ends[0] - way.scaled(STEP) }
        } else {
            let way = to - from;
            let way = Vec2 { x: -way.y, y: way.x }.scaled(1.0 / way.length().max(1.0));
            let middle = (from + to).scaled(0.5);
            let new = Slot { ends: [middle - way.scaled(STEP), middle + way.scaled(STEP)], width };
            slots.push(new);
        }
        if !join(&mut slots) || !slots.iter().all(|s| s.length() <= LONGEST && is_free(f, s)) {
            return None;
        }
    }
    None
}

/// Slots that run into each other become one, if they lie in one line. Otherwise they do not work.
fn join(slots: &mut Vec<Slot>) -> bool {
    for i in 0..slots.len() {
        for j in i + 1..slots.len() {
            let (a, b) = (slots[i], slots[j]);
            if !a.shape().touches(&b.shape(), 2 * EDGE) {
                continue;
            }
            let way = a.way();
            let off = |p: Vec2| (p - a.ends[0]).cross(way).abs();
            if b.ends.iter().any(|&p| off(p) > f64::from(SLOT) / 2.0) {
                return false;
            }
            let along = |p: Vec2| (p - a.ends[0]).dot(way);
            let all = [a.ends[0], a.ends[1], b.ends[0], b.ends[1]].map(along);
            let (low, high) = all.iter().fold((f64::MAX, f64::MIN), |m, &v| (m.0.min(v), m.1.max(v)));
            slots[i].ends = [a.ends[0] + way.scaled(low), a.ends[0] + way.scaled(high)];
            slots.remove(j);
            return join(slots);
        }
    }
    true
}

fn is_free(f: &Footprint, slot: &Slot) -> bool {
    let shape = slot.shape();
    (0..f.pads.len() as u32).all(|i| !pad_shapes(f, i).iter().any(|p| p.touches(&shape, EDGE - MM / 1000)))
}

/// Points on two pads towards each other: where the line between their middles leaves their copper.
fn nearest(f: &Footprint, i: u32, j: u32) -> (Vec2, Vec2) {
    let [a, b] = [i, j].map(|k| f.pads[k as usize].position.vec());
    let edge = |k: u32, from: Vec2, to: Vec2| {
        let shapes = pad_shapes(f, k);
        let is_in = |t: f64| {
            let at = Shape::Circle { center: (from + (to - from).scaled(t)).round(), radius: 0 };
            shapes.iter().any(|s| s.touches(&at, 0))
        };
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..20 {
            let middle = (low + high) / 2.0;
            if is_in(middle) { low = middle } else { high = middle }
        }
        from + (to - from).scaled(low)
    };
    (edge(i, a, b), edge(j, b, a))
}

fn crosses([a, b]: [Vec2; 2], [c, d]: [Vec2; 2]) -> bool {
    let side = |p: Vec2, q: Vec2, r: Vec2| (q - p).cross(r - p);
    side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0
}

/// The ways along the surface that are too short between pins of a part, the shortest first: the numbers of
/// the pads and the points of the way. `None` if it cannot be told.
fn short_ways(board: &Board, f: &Footprint, gaps: &Gaps, slots: &[Slot]) -> Option<Vec<([String; 2], Vec<Pt>)>> {
    let tried = on_its_own(board, f, slots)?;
    let checked = ecad_drc::check(gaps.alone(board, tried.clone()), true);
    if checked.rule_error.is_some() {
        return None;
    }
    let of = tried.footprints.first()?;
    let number = |n: NodeId| of.pads.iter().find(|p| p.node == n).map(|p| p.number.clone());
    let mut found: Vec<(Nm, [String; 2], Vec<Pt>)> = Vec::new();
    for f in checked.findings.into_iter().filter(|f| f.kind == ecad_drc::Kind::Creepage) {
        let [a, b, ..] = &f.items[..] else { continue };
        if let (Some(a), Some(b), Some(actual)) = (number(a.node), number(b.node), f.actual)
            && !f.rule.as_deref().is_some_and(|r| r.contains("mains wire"))
        {
            found.push((actual, [a, b], f.path));
        }
    }
    found.sort_by_key(|f| f.0);
    Some(found.into_iter().map(|f| (f.1, f.2)).collect())
}

pub(crate) fn has_slot(f: &Footprint) -> bool {
    f.pads.iter().any(|p| p.kind == PadKind::Mechanical && p.drill.is_some_and(|d| d.slot))
}

/// Whether the ways along the surface between the pins of a part are long enough.
pub(crate) fn is_far_around(board: &Board, f: &Footprint, gaps: &Gaps) -> bool {
    has_slot(f) && short_ways(board, f, gaps, &[]).is_some_and(|w| w.is_empty())
}

/// A board with only this part on it, far from the edge.
fn on_its_own(board: &Board, f: &Footprint, slots: &[Slot]) -> Option<Board> {
    let old = &board.doc;
    let mut doc = Doc::parse("(kicad_pcb)").ok()?;
    let root = doc.root();
    for n in old.args(old.root()) {
        if matches!(old.head(n), Some("version" | "generator" | "general" | "layers" | "setup" | "net")) {
            let own = doc.import(old, n);
            doc.append(root, own);
        }
    }
    let part = doc.import(old, f.node);
    for s in slots {
        let pad = doc.new_from_text(&s.text(f)).ok()?;
        doc.append(part, pad);
    }
    doc.append(root, part);
    let room = Rect::of(f.pads.iter().map(|p| p.position)).grown(40 * MM);
    let edge = format!(
        "(gr_rect (start {} {}) (end {} {}) (stroke (width 0.1) (type solid)) (fill no) (layer \"Edge.Cuts\"))",
        format_mm(room.min.x), format_mm(room.min.y), format_mm(room.max.x), format_mm(room.max.y)
    );
    let edge = doc.new_from_text(&edge).ok()?;
    doc.append(root, edge);
    Board::parse(doc.write(Style::default())).ok()
}
