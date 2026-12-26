//! Pads and vias, both of which are made from padstacks.

use super::Converter;
use super::draw::{angle, length};
use super::layers::Shown;
use crate::design::{self, Form, LayerKind};
use ecad_geom::{Angle, Chain, Geometry, Nm, Pt, pt};
use ecad_import::board::*;
use ecad_import::{Level, growth, stack};
use ecad_poly::PolySet;

/// How far lines may be off that stand for a curve.
const ERROR: f64 = 5_000.0;

/// The layers of padstacks: the side of the part, the other one, and those between them.
const FRONT: i32 = -2;
const BACK: i32 = -1;
const INNER: i32 = 0;

/// The thermal relief that a padstack asks for.
fn thermal(s: &design::Stack) -> Option<Thermal> {
    s.rows.iter().find_map(|r| match r.form {
        Form::Thermal { angle: turn, outer, spoke, spokes, .. } if spokes > 0 => Some(Thermal {
            gap: Some(length((outer - r.size) / 2.0)).filter(|g| *g > 0 && outer > r.size),
            spoke: Some(length(spoke)).filter(|s| *s > 0),
            angle: Some(angle(turn)),
        }),
        _ => None,
    })
}

fn is_copper(f: Form) -> bool {
    !matches!(f, Form::Thermal { .. } | Form::Anti { .. } | Form::Odd)
}

/// The shape on one layer: that for just this layer, or the one for its place in the board.
fn row(s: &design::Stack, layer: i32, place: i32) -> Option<&design::Copper> {
    let on = |n: i32| s.rows.iter().find(|r| r.layer == n && is_copper(r.form));
    (layer > 0).then(|| on(layer)).flatten().or_else(|| on(place))
}

/// The angle that most shapes of a pad have.
fn base(s: &design::Stack) -> f64 {
    let finger = s.rows.iter().find_map(|r| match r.form {
        Form::Finger { angle, .. } => Some(angle),
        _ => None,
    });
    finger.or(s.slot.map(|s| s.angle)).unwrap_or_default()
}

/// Copper that is turned against the pad it belongs to.
fn turned(c: &Copper, by: Angle) -> Copper {
    let pad = Pad {
        copper: Stack::Same(c.clone()),
        angle: by,
        ..Pad::smd("", Pt::default(), Pt::default(), LayerSet::of(&[Layer::F_CU]))
    };
    let area = pad.area_on(Layer::F_CU);
    custom(area).unwrap_or_else(|| c.clone())
}

/// Copper of any shape, around the place of the pad.
fn custom(area: PolySet) -> Option<Copper> {
    let mut area = area;
    area.fracture();
    let zero = Pt::default();
    let near = area.polygons.iter().filter(|p| p.contains(zero)).flat_map(|p| p.rings());
    let near = near.flat_map(|r| ecad_poly::edges(r)).map(|e| e.distance_to(zero)).min();
    let across = near.map_or(0, |n| (i64::from(n) * 9 / 5) as Nm).clamp(1_000, 2_000_000);
    let one = |p: ecad_poly::Polygon| {
        Drawing::filled(Geometry::Polygon(Chain::from_points(p.outline)), Layer::F_CU)
    };
    let shapes: Vec<Drawing> = area.polygons.into_iter().map(one).collect();
    let shape = PadShape::Custom { round_anchor: true, shapes: shapes.clone() };
    (!shapes.is_empty()).then_some(Copper { shape, size: pt(across, across), offset: zero })
}

/// The copper of a shape in a pad with an angle. `None` if there is none.
fn copper(c: &design::Copper, base: f64) -> Option<Copper> {
    let size = length(c.size);
    if size <= 0 {
        return None;
    }
    let zero = Pt::default();
    let corners = Corners { top_left: true, top_right: true, bottom_left: true, bottom_right: true };
    let cut = |corner: f64, short: f64| {
        let part = (corner.abs() / short.max(1.0)).min(0.5);
        match corner {
            0.0 => PadShape::Rect,
            c if c > 0.0 => PadShape::RoundRect { radius: part },
            _ => PadShape::Chamfered { radius: 0.0, chamfer: part, corners },
        }
    };
    Some(match c.form {
        Form::Round => Copper { shape: PadShape::Circle, size: pt(size, size), offset: zero },
        Form::Ring { inner } => {
            let circle = |r: Nm| {
                let g = Geometry::Circle { center: zero, radius: r };
                ecad_import::outline::filled(&g)
            };
            let hole = length(inner) / 2;
            if hole <= 0 || hole * 2 >= size {
                return Some(Copper { shape: PadShape::Circle, size: pt(size, size), offset: zero });
            }
            let mut ring = circle(size / 2);
            ring.subtract(&circle(hole));
            return custom(ring);
        }
        // It stays upright when the pad has an angle for its hole or for other layers.
        Form::Square { corner } => {
            let own = Copper { shape: cut(corner, c.size), size: pt(size, size), offset: zero };
            if (base / 90.0).fract() == 0.0 { own } else { turned(&own, Angle(-base).normalized()) }
        }
        Form::Finger { round, angle: turn, length: long, offset, corner } => {
            let (long, off) = (length(long), offset.round() as Nm);
            if long <= 0 {
                return None;
            }
            let short = f64::from(size.min(long));
            let shape = if round { PadShape::Oval } else { cut(corner, short) };
            let shape = if round && size == long { PadShape::Circle } else { shape };
            let own = Copper { shape, size: pt(long, size), offset: pt(off, 0) };
            match Angle(turn - base).normalized().0 {
                0.0 => own,
                180.0 => Copper { offset: pt(-off, 0), ..own },
                90.0 => Copper { size: pt(size, long), offset: pt(0, -off), ..own },
                270.0 => Copper { size: pt(size, long), offset: pt(0, off), ..own },
                other => turned(&own, Angle(other)),
            }
        }
        _ => return None,
    })
}

/// The mask of a side: the layers that the film takes pads from, and how it changes them.
#[derive(Clone, Debug, Default)]
pub struct Openings {
    /// How much larger openings are than pads, on each side of the pad.
    pub growth: Nm,
    /// Pads of the copper layer are in it.
    pub from_copper: bool,
    /// Layers with shapes of their own for it.
    pub own: Vec<i32>,
    pub vias: bool,
    pub tests: bool,
}

impl Openings {
    /// Openings on a side for mask (or paste), from its film if there is one.
    pub fn read(shown: Option<&Shown>, copper: i32, kind: LayerKind, own: Vec<i32>) -> Openings {
        let Some(f) = shown else {
            return Openings { from_copper: true, own, ..Openings::default() };
        };
        let on = |n: i32| f.layers.get(&n);
        // A film can show a layer whose pads the padstack has for this film only.
        let special = f.layers.iter().filter(|(n, l)| **n != copper && l.pads);
        let special = special.map(|(n, _)| *n);
        let any = f.layers.values().any(|l| l.pads);
        let mut own: Vec<i32> = own.into_iter().chain(special).collect();
        own.sort_unstable();
        own.dedup();
        let vias = kind == LayerKind::Mask && f.layers.values().any(|l| l.vias);
        Openings {
            growth: length(f.oversize / 2.0) * if f.oversize < 0.0 { -1 } else { 1 },
            from_copper: on(copper).is_some_and(|l| l.pads) || !any,
            own,
            vias,
            tests: f.layers.values().any(|l| l.tests),
        }
    }
}

impl Converter<'_> {
    /// The shapes of a padstack on our copper layers.
    fn shapes(&self, s: &design::Stack, base: f64) -> Vec<(Layer, Option<Copper>)> {
        let count = self.layers.copper_len() as i32;
        (1..=count)
            .filter_map(|n| {
                let place = match n {
                    1 => FRONT,
                    n if n == count => BACK,
                    _ => INNER,
                };
                let own = row(s, n, place).and_then(|r| copper(r, base));
                Some((self.layers.copper(n)?, own))
            })
            .collect()
    }

    /// The pads that a padstack makes, as seen when its part is on the front: one with copper, and
    /// others for what is different on another side or in the mask.
    pub fn pad(&mut self, s: &design::Stack, number: &str, at: Pt, net: Net, decal: &str) -> Vec<Pad> {
        let base = base(s);
        let turn = angle(base);
        let drill = length(s.drill);
        let mut off = Pt::default();
        let hole = (drill > 0).then(|| match s.slot {
            Some(slot) if length(slot.length) > drill => {
                let long = length(slot.length);
                let across = Angle(slot.angle - base).normalized().0;
                let is_across = across == 90.0 || across == 270.0;
                off = pt(slot.offset.round() as Nm, 0).rotated(Angle(across));
                Hole { size: if is_across { pt(drill, long) } else { pt(long, drill) }, slot: true }
            }
            _ => Hole { size: pt(drill, drill), slot: false },
        });
        // A pad lies where its hole is.
        let position = at + off.rotated(turn);
        let moved = |c: Copper| Copper { offset: c.offset - off, ..c };
        let mut all = self.shapes(s, base);
        all.iter_mut().for_each(|(_, c)| *c = c.take().map(moved));
        if hole.is_none() {
            return self.surface_pads(s, &all, number, (position, turn), net);
        }
        let size = hole.map_or(Pt::default(), |h| h.size);
        let bare = Copper {
            shape: if size.x == size.y { PadShape::Circle } else { PadShape::Oval },
            size,
            offset: Pt::default(),
        };
        let covers = |c: &Copper| {
            matches!(c.shape, PadShape::Custom { .. }) || c.size.x > size.x || c.size.y > size.y
        };
        let has_copper = all.iter().filter_map(|(_, c)| c.as_ref()).any(covers);
        let plated = s.plated || (has_copper && net != 0);
        if plated && !s.plated {
            let text = "Holes that were not plated, but have copper with a net around them. KiCad knows them as plated only";
            self.report.item(Level::Changed, text, decal);
        }
        let kind = if plated { PadKind::ThroughHole } else { PadKind::Mechanical };
        let inner_empty = all.len() > 2 && all[1..all.len() - 1].iter().all(|(_, c)| c.is_none());
        let mut layers: Vec<(Layer, Copper)> =
            all.iter().map(|(l, c)| (*l, c.clone().unwrap_or_else(|| bare.clone()))).collect();
        // KiCad's additional layer.
        for l in self.layers.copper_layers() {
            if layers.iter().all(|k| k.0 != l) {
                layers.push((l, bare.clone()));
            }
        }
        layers.sort_by_key(|(l, _)| l.copper_depth());
        let outer = [layers.first(), layers.last()].map(|l| l.map_or(bare.clone(), |l| l.1.clone()));
        let mut set = self.board.copper_set();
        let mut out = Vec::new();
        let mut margin = None;
        for (side, layer) in [Layer::F_MASK, Layer::B_MASK].into_iter().enumerate() {
            match self.opening(s, base, side, &outer[side], LayerKind::Mask) {
                Opening::None => {}
                Opening::Grown(g) if margin.is_none_or(|m: Nm| (m - g).abs() <= 1_000) => {
                    margin = Some(g);
                    set.insert(layer);
                }
                Opening::Grown(g) => {
                    // KiCad has one distance for both sides. The larger one is only for this side.
                    set.insert(layer);
                    margin = margin.map(|m| m.min(g));
                    self.uneven = true;
                }
                Opening::Own(c) => out.push(Pad {
                    angle: turn,
                    copper: Stack::Same(moved(c)),
                    mask_margin: Some(0),
                    ..Pad::smd("", position, Pt::default(), LayerSet::of(&[layer]))
                }),
            }
        }
        let relief = thermal(s).filter(|_| plated);
        out.insert(
            0,
            Pad {
                kind,
                angle: turn,
                hole,
                net: if plated { net } else { 0 },
                copper: stack(layers.into_iter()),
                mask_margin: margin.filter(|m| Some(*m) != self.board.mask_margin),
                unconnected: match kind {
                    PadKind::ThroughHole if inner_empty => Unconnected::KeepEnds,
                    _ => Unconnected::Keep,
                },
                thermal: relief,
                ..Pad::smd(if plated { number } else { "" }, position, Pt::default(), set)
            },
        );
        out
    }

    /// Pads without a hole: one for each layer that has some copper.
    fn surface_pads(
        &mut self,
        s: &design::Stack,
        all: &[(Layer, Option<Copper>)],
        number: &str,
        (position, turn): (Pt, Angle),
        net: Net,
    ) -> Vec<Pad> {
        let mut out = Vec::new();
        for (layer, own) in all {
            let side = usize::from(*layer == Layer::B_CU);
            let outer = !matches!(layer.copper_depth(), Some(d) if d > 0 && *layer != Layer::B_CU);
            let Some(own) = own else {
                continue;
            };
            let mut set = LayerSet::of(&[*layer]);
            let mut margins = [None, None];
            let masks = [Layer::F_MASK, Layer::B_MASK];
            let pastes = [Layer::F_PASTE, Layer::B_PASTE];
            let mut others = Vec::new();
            for (i, (kind, on)) in
                [(LayerKind::Mask, masks), (LayerKind::Paste, pastes)].into_iter().enumerate()
            {
                if !outer {
                    continue;
                }
                match self.opening(s, base(s), side, own, kind) {
                    Opening::None => {}
                    Opening::Grown(g) => {
                        margins[i] = Some(g);
                        set.insert(on[side]);
                    }
                    Opening::Own(c) => others.push(Pad {
                        angle: turn,
                        copper: Stack::Same(c),
                        mask_margin: Some(0),
                        ..Pad::smd("", position, Pt::default(), LayerSet::of(&[on[side]]))
                    }),
                }
            }
            let [mask, paste] = margins;
            out.push(Pad {
                angle: turn,
                net,
                copper: Stack::Same(own.clone()),
                mask_margin: mask.filter(|m| Some(*m) != self.board.mask_margin),
                paste_margin: paste.filter(|m| *m != 0),
                ..Pad::smd(number, position, Pt::default(), set)
            });
            out.extend(others);
        }
        if out.is_empty() {
            out = self.bare_openings(s, position, turn);
        }
        out
    }

    /// Openings of a padstack that has no copper, whose shapes are drawn in the footprint.
    fn bare_openings(&mut self, s: &design::Stack, position: Pt, turn: Angle) -> Vec<Pad> {
        let mut out = Vec::new();
        for (side, on) in
            [[Layer::F_MASK, Layer::F_PASTE], [Layer::B_MASK, Layer::B_PASTE]].iter().enumerate()
        {
            for (kind, layer) in [LayerKind::Mask, LayerKind::Paste].into_iter().zip(on) {
                let openings = self.openings(kind, side).clone();
                let own = openings.own.iter().find_map(|n| s.rows.iter().find(|r| r.layer == *n));
                let Some(c) = own.and_then(|r| copper(r, base(s))) else { continue };
                out.push(Pad {
                    angle: turn,
                    copper: Stack::Same(c),
                    mask_margin: Some(0),
                    ..Pad::smd("", position, Pt::default(), LayerSet::of(&[*layer]))
                });
            }
        }
        out
    }

    fn openings(&self, kind: LayerKind, side: usize) -> &Openings {
        if kind == LayerKind::Mask { &self.masks[side] } else { &self.pastes[side] }
    }

    /// What a pad has in the mask or paste of a side.
    fn opening(
        &self,
        s: &design::Stack,
        base: f64,
        side: usize,
        pad: &Copper,
        kind: LayerKind,
    ) -> Opening {
        let o = self.openings(kind, side);
        let own = o.own.iter().filter_map(|n| s.rows.iter().find(|r| r.layer == *n));
        let mut own = own.filter(|r| is_copper(r.form)).peekable();
        if own.peek().is_none() {
            return if o.from_copper { Opening::Grown(o.growth) } else { Opening::None };
        }
        let largest = own.max_by(|a, b| a.size.total_cmp(&b.size));
        let Some(c) = largest.and_then(|r| copper(r, base)) else { return Opening::None };
        match growth(pad, &c) {
            Some(g) => Opening::Grown(g + o.growth),
            None => Opening::Own(c),
        }
    }

    /// A via.
    pub fn via(&mut self, v: &design::ViaType, at: Pt, net: Net) -> Option<Via> {
        let drill = length(v.stack.drill);
        if drill <= 0 {
            return None;
        }
        let count = self.layers.copper_len() as i32;
        let (from, to) = (v.from.min(v.to), v.from.max(v.to));
        let partial = from > 0 && (from > 1 || to < count) && to <= count;
        let (from, to) = if partial { (from, to) } else { (1, count) };
        let mut sizes: Vec<(Layer, Nm)> = Vec::new();
        for n in from..=to {
            let place = match n {
                n if n == from => FRONT,
                n if n == to => BACK,
                _ => INNER,
            };
            let Some(r) = row(&v.stack, n, place) else { continue };
            if !matches!(r.form, Form::Round) {
                let text = "Vias that are not round now are";
                self.report.item(Level::Changed, text, v.name.as_str());
            }
            let size = length(r.size);
            sizes.extend(self.layers.copper(n).map(|l| (l, size)));
        }
        let size = sizes.first().map(|s| s.1).filter(|s| *s > drill);
        let size = size.or_else(|| sizes.iter().map(|s| s.1).max()).unwrap_or(0);
        let size = if size > drill { size } else { drill + drill / 2 };
        sizes.iter_mut().filter(|s| s.1 < drill).for_each(|s| s.1 = drill);
        sizes.retain(|s| s.1 != size);
        let open = |side: usize| {
            let o = &self.masks[side];
            let own = o.own.iter().any(|n| v.stack.rows.iter().any(|r| r.layer == *n && r.size > 0.0));
            o.vias || (own && self.layers.films.is_empty())
        };
        let (top, bottom) = (self.layers.copper(from)?, self.layers.copper(to)?);
        Some(Via {
            position: at,
            hole: drill,
            size,
            sizes,
            top,
            bottom,
            micro: to == from + 1 && count > 2 && drill <= LASER,
            net,
            locked: false,
            tented: (Some(!open(0)), Some(!open(1))),
            filled: false,
            capped: false,
            unconnected: Unconnected::Keep,
            group: None,
        })
    }
}

/// The largest holes that are made with a laser.
const LASER: Nm = 150_000;

enum Opening {
    None,
    /// As the pad, and this much larger all around.
    Grown(Nm),
    /// With a shape of its own.
    Own(Copper),
}
