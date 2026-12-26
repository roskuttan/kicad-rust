//! What a board is made of, from the front to the back.

use crate::field::{Coat, Section, Sheet, Strip};
use ecad_board::{Board, Layer};
use ecad_geom::{Nm, parse_mm};
use ecad_sexpr::NodeId;

/// Usual thicknesses, in millimetres.
const COPPER: f64 = 0.035;
const MASK: Coat = Coat { permittivity: 3.5, loss: 0.025, height: 0.02 };
/// The outer insulation of boards with many layers, as most makers build them.
const OUTER: f64 = 0.2;
const PERMITTIVITY: f64 = 4.4;
const LOSS: f64 = 0.02;
const AIR: Sheet = Sheet { permittivity: 1.0, loss: 0.0, height: 0.0 };
/// Stands for no plane at all. The field does not reach that far.
const FAR: f64 = 10.0;

/// How well the stack is known.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Known {
    /// The board says what it is made of.
    Described,
    /// The board gives a stack, but all insulation is equally thick, as KiCad fills it in at first.
    /// Hardly any maker builds boards with four or more layers like that.
    Untouched,
    /// The board says nothing. This is how such boards are usually made.
    Assumed,
}

/// Copper layers with what lies between them. Lengths are in millimetres.
#[derive(Clone, PartialEq, Debug)]
pub struct Stack {
    pub copper: Vec<Copper>,
    /// What lies behind each copper layer but the last.
    pub between: Vec<Insulation>,
    /// Solder mask on the front and on the back.
    pub masks: [Option<Coat>; 2],
    pub known: Known,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Copper {
    pub layer: Layer,
    pub thickness: f64,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Insulation {
    /// From the front to the back.
    pub sheets: Vec<Sheet>,
    /// It was soft when the board was pressed, so it fills the room beside the copper next to it.
    pub flows: bool,
}

impl Insulation {
    pub fn height(&self) -> f64 {
        self.sheets.iter().map(|s| s.height).sum()
    }

    /// The material nearest to the copper before it, or after it.
    fn touching(&self, after: bool) -> Sheet {
        let sheet = if after { self.sheets.last() } else { self.sheets.first() };
        sheet.copied().unwrap_or(Sheet { permittivity: PERMITTIVITY, loss: LOSS, height: 0.0 })
    }
}

/// The planes that a line on a layer has around it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Place {
    pub layer: Layer,
    /// The nearest plane towards the front of the board.
    pub front: Option<Layer>,
    /// The nearest plane towards the back.
    pub back: Option<Layer>,
    /// How far ground copper on the same layer stays away, on both sides.
    pub beside: Option<Nm>,
}

impl Stack {
    pub fn of(board: &Board) -> Stack {
        let mut copper: Vec<Layer> =
            board.layers.iter().map(|l| l.layer).filter(|l| l.is_copper()).collect();
        copper.sort_by_key(|l| l.copper_depth());
        copper.dedup();
        Stack::described(board, &copper).unwrap_or_else(|| {
            let has = |l| board.layers.iter().any(|d| d.layer == l);
            let thickness =
                Some(board.thickness).filter(|t| *t > 0).map_or(1.6, |t| t as f64 * 1e-6);
            let mut stack = Stack::usual(&copper, thickness);
            stack.masks = [Layer::F_MASK, Layer::B_MASK].map(|l| has(l).then_some(MASK));
            stack
        })
    }

    /// How boards with these copper layers are mostly made.
    pub fn usual(copper: &[Layer], thickness: f64) -> Stack {
        let count = copper.len().saturating_sub(1);
        let mut rest = thickness - COPPER * copper.len() as f64;
        rest = rest.max(0.05 * count as f64);
        let outer =
            if count >= 3 { OUTER.min(rest / count as f64) } else { rest / count.max(1) as f64 };
        let inner = (rest - 2.0 * outer) / count.saturating_sub(2).max(1) as f64;
        let between = (0..count).map(|i| {
            let is_outer = i == 0 || i + 1 == count;
            let height = if is_outer { outer } else { inner };
            Insulation {
                sheets: vec![Sheet { permittivity: PERMITTIVITY, loss: LOSS, height }],
                flows: count >= 3 && i % 2 == 0,
            }
        });
        Stack {
            copper: copper.iter().map(|&layer| Copper { layer, thickness: COPPER }).collect(),
            between: between.collect(),
            masks: [Some(MASK); 2],
            known: Known::Assumed,
        }
    }

    /// What the board's own list says. `None` if there is none or if it is about other layers.
    fn described(board: &Board, copper: &[Layer]) -> Option<Stack> {
        let doc = &board.doc;
        let list = doc.find(doc.find(doc.root(), "setup")?, "stackup")?;
        let mut stack = Stack {
            copper: Vec::new(),
            between: Vec::new(),
            masks: [None; 2],
            known: Known::Described,
        };
        let mut open = Insulation::default();
        for n in doc.find_all(list, "layer") {
            let name = doc.text(doc.arg(n, 0)?);
            let layer = Layer::from_name(&name).filter(|l| l.name() == name);
            let sheets = sheets(board, n);
            let height: f64 = sheets.iter().map(|s| s.height).sum();
            let kind =
                doc.find(n, "type").and_then(|k| doc.arg(k, 0)).map(|a| doc.text(a).to_lowercase());
            match layer {
                Some(layer) if layer.is_copper() => {
                    if stack.copper.iter().any(|c| c.layer == layer) {
                        // Old versions could write everything twice.
                        break;
                    }
                    if !stack.copper.is_empty() {
                        stack.between.push(std::mem::take(&mut open));
                    }
                    let thickness = if height > 0.0 { height } else { COPPER };
                    stack.copper.push(Copper { layer, thickness });
                }
                Some(Layer::F_MASK | Layer::B_MASK) => {
                    let first = sheets.first().copied().filter(|s| s.permittivity > 1.0);
                    let coat = first
                        .filter(|_| height > 0.0)
                        .map_or(MASK, |s| Coat { height, permittivity: s.permittivity, loss: s.loss });
                    stack.masks[usize::from(layer == Some(Layer::B_MASK))] = Some(coat);
                }
                None if !stack.copper.is_empty() => {
                    open.flows |= kind.is_some_and(|k| k.contains("prepreg"));
                    open.sheets.extend(sheets);
                }
                _ => {}
            }
        }
        let same = stack.copper.iter().map(|c| c.layer).eq(copper.iter().copied());
        if !same || stack.between.iter().any(|b| b.height() <= 0.0) {
            return None;
        }
        let first = stack.between.first().map_or(0.0, Insulation::height);
        let even = stack.between.iter().all(|b| (b.height() - first).abs() < 0.02 * first);
        if stack.copper.len() >= 4 && even && first > 1.5 * OUTER {
            stack.known = Known::Untouched;
        }
        Some(stack)
    }

    /// The place of a layer, counted from the front.
    pub fn position(&self, layer: Layer) -> Option<usize> {
        self.copper.iter().position(|c| c.layer == layer)
    }

    /// The thickness of a layer's copper, in millimetres.
    pub fn thickness(&self, layer: Layer) -> f64 {
        self.position(layer).map_or(COPPER, |i| self.copper[i].thickness)
    }

    /// The insulation between two layers and the copper between those, in millimetres.
    pub fn distance(&self, a: Layer, b: Layer) -> Option<f64> {
        let (a, b) = (self.position(a)?, self.position(b)?);
        let (a, b) = (a.min(b), a.max(b));
        if a == b {
            return Some(0.0);
        }
        let copper: f64 = self.copper[a + 1..b].iter().map(|c| c.thickness).sum();
        Some(copper + self.between[a..b].iter().map(Insulation::height).sum::<f64>())
    }

    /// From one surface of the copper to the other.
    pub fn height(&self) -> f64 {
        let copper: f64 = self.copper.iter().map(|c| c.thickness).sum();
        copper + self.between.iter().map(Insulation::height).sum::<f64>()
    }

    /// What lies between layer `from` and layer `to`, or the surface if there is no `to`, starting
    /// at `from`. Copper on the way is taken as absent, with its room filled.
    fn way(&self, from: usize, to: Option<usize>, backwards: bool) -> Vec<Sheet> {
        let mut out = Vec::new();
        let mut at = from;
        loop {
            let next = if backwards {
                at.checked_sub(1)
            } else {
                Some(at + 1).filter(|&n| n < self.copper.len())
            };
            let Some(next) = next else { break };
            let gap = &self.between[at.min(next)];
            let sheets = gap.sheets.iter().copied();
            if backwards {
                out.extend(sheets.rev())
            } else {
                out.extend(sheets)
            }
            at = next;
            if Some(next) == to {
                return out;
            }
            out.push(Sheet { height: self.copper[next].thickness, ..self.beside_copper(next) });
        }
        // Up to the surface, and the mask on it.
        out.extend(
            self.masks[usize::from(!backwards)]
                .map(|m| Sheet { permittivity: m.permittivity, loss: m.loss, height: m.height }),
        );
        out
    }

    /// The permittivity of what fills the room between the copper of an inner layer.
    pub(crate) fn beside(&self, i: usize) -> f64 {
        self.beside_copper(i).permittivity
    }

    /// What fills the room between tracks of an inner layer.
    fn beside_copper(&self, i: usize) -> Sheet {
        let before = i.checked_sub(1).map(|i| &self.between[i]);
        let after = self.between.get(i);
        match (before, after) {
            (Some(b), Some(a)) if a.flows && !b.flows => a.touching(false),
            (Some(b), _) => b.touching(true),
            (None, Some(a)) => a.touching(false),
            (None, None) => AIR,
        }
    }

    /// The cut across tracks at a place, given with their left and right ends in millimetres.
    pub fn section(&self, place: &Place, tracks: &[(f64, f64)]) -> Option<Section> {
        let i = self.position(place.layer)?;
        let index = |l: Option<Layer>| l.and_then(|l| self.position(l));
        let front = index(place.front).filter(|&p| p < i);
        let back = index(place.back).filter(|&p| p > i);
        let copper = self.copper[i].thickness;
        // Seen with a plane below, if there is any.
        let turned = back.is_none() && front.is_some();
        let (near, far) = if turned { (front, None) } else { (back, front) };
        let mut below = self.way(i, near, turned);
        if near.is_none() {
            below.push(Sheet { height: FAR, ..AIR });
        }
        below.reverse();
        let mut above = Vec::new();
        let is_outside = if turned { i + 1 == self.copper.len() } else { i == 0 };
        if !is_outside {
            above.push(Sheet { height: copper, ..self.beside_copper(i) });
            above.extend(self.way(i, far, !turned));
        }
        let coat = if is_outside { self.masks[usize::from(turned)] } else { None };
        let mut strips: Vec<Strip> =
            tracks.iter().map(|&(left, right)| Strip { left, right, is_ground: false }).collect();
        strips.sort_by(|a, b| a.left.total_cmp(&b.left));
        if let (Some(gap), Some(a), Some(z)) =
            (place.beside, strips.first().copied(), strips.last().copied())
        {
            let gap = (gap as f64 * 1e-6).max(0.01);
            let height: f64 = below.iter().map(|s| s.height).sum::<f64>().min(2.0);
            let wide = 6.0 * height.max(gap).max(a.right - a.left);
            strips.insert(
                0,
                Strip { left: a.left - gap - wide, right: a.left - gap, is_ground: true },
            );
            strips.push(Strip {
                left: z.right + gap,
                right: z.right + gap + wide,
                is_ground: true,
            });
        }
        Some(Section { below, above, is_covered: far.is_some(), coat, copper, strips })
    }
}

/// The materials of one entry, which can have several on top of each other.
fn sheets(board: &Board, n: NodeId) -> Vec<Sheet> {
    let doc = &board.doc;
    let new = Sheet { permittivity: 0.0, loss: LOSS, height: 0.0 };
    let mut out = vec![new];
    for a in doc.args(n).skip(1) {
        let last = out.last_mut().expect("starts with one");
        match doc.head(a) {
            None if doc.raw(a) == "addsublayer" => out.push(new),
            Some(head @ ("thickness" | "epsilon_r" | "loss_tangent")) => {
                let Some(value) = doc.arg(a, 0).map(|v| doc.text(v)) else { continue };
                match head {
                    "thickness" => last.height = parse_mm(&value).unwrap_or(0) as f64 * 1e-6,
                    "epsilon_r" => last.permittivity = value.parse().unwrap_or(0.0),
                    _ => last.loss = value.parse().unwrap_or(LOSS),
                }
            }
            _ => {}
        }
    }
    out.retain(|s| s.height > 0.0);
    for s in &mut out {
        if s.permittivity < 1.0 {
            s.permittivity = PERMITTIVITY;
        }
    }
    out
}
