use super::parts::hidden;
use super::{Converter, Owner, angle};
use crate::layers::Place;
use crate::records::{self, Expansion, HoleShape, PadLayer, PadShape as Shape, StackMode, layer};
use crate::scope::{Subject, What};
use ecad_geom::{Angle, Geometry, Nm, Pt, pt};
use ecad_import::board::*;
use ecad_import::{Level, outline};

/// How much of the corners an octagon cuts off, as a part of its shorter side.
const OCTAGON: f64 = 0.25;

fn copper(l: &PadLayer, hole: bool) -> Copper {
    let size = pt(l.size.x.max(1), l.size.y.max(1));
    let equal = size.x == size.y;
    let shape = match (l.shape, l.corner) {
        (Shape::Round, Some(100)) if equal => PadShape::Circle,
        (Shape::Round, Some(0)) | (Shape::Rect, _) => PadShape::Rect,
        (Shape::Round, Some(p)) => PadShape::RoundRect { radius: p as f64 / 200.0 },
        (Shape::Round, None) if equal => PadShape::Circle,
        (Shape::Round, None) => PadShape::Oval,
        (Shape::Octagon, _) => PadShape::Chamfered {
            radius: 0.0,
            chamfer: OCTAGON,
            corners: Corners {
                top_left: true,
                top_right: true,
                bottom_left: true,
                bottom_right: true,
            },
        },
    };
    // It only counts for pads with a hole.
    Copper { shape, size, offset: if hole { l.offset } else { Pt::default() } }
}

/// The same copper in a pad that is turned further by `by`.
fn turned_back(c: &Copper, by: Angle) -> Copper {
    if c.shape == PadShape::Circle && c.offset == Pt::default() {
        return c.clone();
    }
    let area = c.area(Pt::default(), -by);
    let (_, room) = area.polygons.first().map(outline::deepest).unwrap_or_default();
    let shapes = area.polygons.iter().flat_map(|p| outline::solid(p, Layer::F_CU)).collect();
    let anchor = (room / 2).max(1_000);
    Copper {
        shape: PadShape::Custom { round_anchor: true, shapes },
        size: pt(anchor, anchor),
        offset: Pt::default(),
    }
}

impl Converter<'_> {
    pub fn read_pads(&mut self) {
        let doc = self.doc;
        for (i, p) in doc.pads.iter().enumerate() {
            let owner = self.owner(p.head.component);
            let on_copper = p.head.layer == layer::MULTI
                || matches!(self.layers.place(p.head.layer), Place::One(l) if l.is_copper());
            if !on_copper && p.hole == 0 {
                self.pad_drawing(p, owner);
                continue;
            }
            let part = match owner {
                Owner::Part(i) => i,
                Owner::Board => self.wrap(p, i),
            };
            self.pad(p, i, part);
        }
    }

    /// A pad on a layer without copper is only a drawing.
    fn pad_drawing(&mut self, p: &records::Pad, owner: Owner) {
        for l in self.layers_of(p.head.layer, "Pads") {
            let c = copper(&p.layers[0], false);
            let size = c.size;
            let part = self.part_angle(owner);
            let at = self.local(owner, p.position);
            let turn = (angle(p.angle) - part).normalized();
            let geometry = match c.shape {
                PadShape::Circle => vec![Geometry::Circle { center: at, radius: size.x / 2 }],
                PadShape::Rect if turn.0 % 90.0 == 0.0 => {
                    let half = pt(size.x / 2, size.y / 2).rotated(turn);
                    vec![Geometry::Rect {
                        a: at - half,
                        b: at + half,
                        radius: 0,
                        angle: Angle::ZERO,
                    }]
                }
                _ => {
                    let area = c.area(at, turn);
                    area.polygons
                        .iter()
                        .flat_map(|p| outline::solid(p, l))
                        .map(|d| d.geometry)
                        .collect()
                }
            };
            for g in geometry {
                self.draw(owner, Drawing::filled(g, l));
            }
        }
    }

    pub fn part_angle(&self, owner: Owner) -> Angle {
        match owner {
            Owner::Board => Angle::ZERO,
            Owner::Part(i) => self.board.footprints[i].angle,
        }
    }

    /// A footprint for a pad that lies on the board by itself.
    fn wrap(&mut self, p: &records::Pad, index: usize) -> usize {
        let mm = |v: Nm| {
            let s = format!("{:.3}", v as f64 / 1e6);
            s.trim_end_matches('0').trim_end_matches('.').to_owned()
        };
        let (kind, prefix) = match (p.hole > 0, p.plated) {
            (true, false) => ("Hole", "H"),
            (true, true) => ("PlatedHole", "H"),
            (false, _) => ("Pad", "PAD"),
        };
        let size = p.layers[0].size;
        let measure =
            if p.hole > 0 { mm(p.hole) } else { format!("{}x{}", mm(size.x), mm(size.y)) };
        let taken = |n: &str| self.board.footprints.iter().any(|f| f.reference() == n);
        let known = self.free_pads.entry(prefix).or_default();
        let name = loop {
            *known += 1;
            let name = format!("{prefix}{known}");
            if !taken(&name) {
                break name;
            }
        };
        let back = p.head.layer == layer::BOTTOM;
        self.board.footprints.push(Footprint {
            key: format!("pad {index}"),
            name: format!("{kind}_{measure}mm"),
            position: p.position,
            angle: angle(p.angle),
            back,
            locked: p.head.locked(),
            fields: vec![
                hidden("Reference", name, back),
                hidden("Value", format!("{kind} {measure} mm"), back),
            ],
            board_only: true,
            not_in_bom: true,
            not_in_positions: true,
            ..Footprint::default()
        });
        self.links.push(Default::default());
        self.board.footprints.len() - 1
    }

    fn pad(&mut self, p: &records::Pad, index: usize, part: usize) {
        let hole = p.hole > 0;
        let slots = self.layers.slots();
        let on = |slot: usize| copper(&p.layers[slot], hole);
        let mut stack = match p.mode {
            StackMode::Simple => Stack::Same(on(0)),
            StackMode::TopMidBottom => {
                let [front, inner, back] = [0, 1, 31].map(on);
                Stack::FrontInnerBack { front, inner, back }
            }
            StackMode::Full => Stack::Custom(slots.iter().map(|(l, s)| (*l, on(*s))).collect()),
        };
        let same = match &stack {
            Stack::Same(_) => true,
            Stack::FrontInnerBack { front, inner, back } => {
                front == back && (inner == front || slots.len() < 3)
            }
            Stack::Custom(all) => all.iter().all(|(_, c)| *c == all[0].1),
        };
        if same {
            stack = Stack::Same(stack.front().clone());
        }
        let single = match self.layers.place(p.head.layer) {
            Place::One(l) if l.is_copper() => Some(l),
            _ => None,
        };
        if let (Some(l), false) = (single, same) {
            let slot = slots.iter().find(|s| s.0 == l).map_or(0, |s| s.1);
            stack = Stack::Same(on(slot));
        }

        let f = &self.board.footprints[part];
        let (position, mut turn) = (f.local(p.position), (angle(p.angle) - f.angle).normalized());
        let name = f.reference().to_owned();
        let drill = hole.then(|| {
            let slot = p.hole_shape == HoleShape::Slot && p.slot > p.hole;
            if !slot {
                return Hole { size: pt(p.hole, p.hole), slot: false };
            }
            match angle(p.slot_angle).0 % 180.0 {
                0.0 => Hole { size: pt(p.slot, p.hole), slot },
                90.0 => Hole { size: pt(p.hole, p.slot), slot },
                other => {
                    // Our slots lie along the pad, so the pad is turned instead of the slot.
                    let by = Angle(other);
                    turn = (turn + by).normalized();
                    stack.each_mut(|c| *c = turned_back(c, by));
                    Hole { size: pt(p.slot, p.hole), slot }
                }
            }
        });
        if p.hole_shape == HoleShape::Square && hole {
            let text = "Square holes became round ones of the same width, as KiCad boards have no square ones";
            self.report.item(Level::Changed, text, format!("{name} pad {}", p.name));
        }

        let net = self.net(p.head.net);
        // Copper that ends where the hole begins can not be plated.
        let ring = p.layers.iter().any(|l| l.size.x > p.hole || l.size.y > p.hole);
        if hole && p.plated && !ring && net == 0 {
            let text = "Plated holes without any copper around them became unplated ones";
            self.report.item(Level::Changed, text, format!("{name} pad {}", p.name));
        }
        let kind = match hole {
            false => PadKind::Smd,
            true if p.plated && (ring || net != 0) => PadKind::ThroughHole,
            true => PadKind::Mechanical,
        };
        let (mask, paste) = self.pad_margins(p, part, net);
        let (connect, thermal) = self.pad_connection(p, part, net);
        let clearance = None;
        let mut pad = Pad {
            // By itself it has no pin, only a name nobody chose.
            number: match (p.head.component, kind) {
                (Some(_), _) => p.name.trim().to_owned(),
                (None, PadKind::Mechanical) => String::new(),
                (None, _) => "1".to_owned(),
            },
            kind,
            position,
            angle: turn,
            layers: LayerSet::EMPTY,
            hole: drill,
            net,
            copper: stack,
            mask_margin: mask
                .iter()
                .flatten()
                .copied()
                .next()
                .filter(|m| *m != self.board.mask_margin),
            paste_margin: paste.filter(|m| *m != self.board.paste_margin),
            clearance,
            connect,
            thermal,
            unconnected: Unconnected::Keep,
            die_length: p.die_length,
            die_delay: p.die_delay * 1e12,
            pin_name: String::new(),
            pin_kind: String::new(),
        };
        let mask_layers = |l: Layer| match l {
            Layer::F_CU => mask[0].map(|_| Layer::F_MASK),
            Layer::B_CU => mask[1].map(|_| Layer::B_MASK),
            _ => None,
        };
        let outer = [Layer::F_CU, Layer::B_CU];
        let mut out = Vec::new();
        match single {
            Some(l) => {
                pad.layers = LayerSet::of(&[l]);
                let paste_layer = match l {
                    Layer::F_CU => Some(Layer::F_PASTE),
                    Layer::B_CU => Some(Layer::B_PASTE),
                    _ => None,
                };
                mask_layers(l).into_iter().for_each(|m| pad.layers.insert(m));
                if let (Some(l), false, true) = (paste_layer, hole, paste.is_some()) {
                    if self.masks.contains_key(&index) {
                        out.extend(self.own_paste(index, &pad, l));
                    } else {
                        pad.layers.insert(l);
                    }
                }
                out.insert(0, pad);
            }
            None if hole => {
                pad.layers = LayerSet::ALL_COPPER;
                outer.into_iter().filter_map(mask_layers).for_each(|m| pad.layers.insert(m));
                out.push(pad);
            }
            // On all layers but without a hole.
            None => {
                pad.layers = LayerSet::ALL_COPPER;
                for l in self.layers.copper().iter() {
                    let Some(c) = pad.copper_on(l).cloned() else { continue };
                    let mut one =
                        Pad { copper: Stack::Same(c), layers: LayerSet::of(&[l]), ..pad.clone() };
                    mask_layers(l).into_iter().for_each(|m| one.layers.insert(m));
                    out.push(one);
                }
            }
        }
        if let [Some(a), Some(b)] = mask
            && a != b
            && single.is_none()
        {
            let text = "Pads with different solder mask openings on front and back got the front one on both";
            self.report.item(Level::Changed, text, format!("{name} pad {}", p.name));
        }
        self.board.footprints[part].pads.extend(out);
    }

    /// What a rule can be asked about for this pad.
    fn pad_subject<'a>(&'a self, p: &'a records::Pad, part: usize, net: Net) -> Subject<'a> {
        let f = &self.board.footprints[part];
        let single = self.layers.get(p.head.layer).filter(|_| p.head.layer != layer::MULTI);
        Subject {
            what: What::Pad,
            net: &self.net_names[net],
            component: if p.head.component.is_some() { f.reference() } else { "" },
            footprint: if p.head.component.is_some() { &f.name } else { "" },
            pins: self.pins.get(part).copied().unwrap_or(1),
            name: p.name.trim(),
            top: single.is_none_or(|l| l == Layer::F_CU),
            bottom: single.is_none_or(|l| l == Layer::B_CU),
            inner: single.is_none(),
            hole: p.hole > 0,
            plated: p.plated,
        }
    }

    /// How far the openings of the solder mask reach over the pad on both sides, and that of the
    /// paste. `None` if there is no opening.
    fn pad_margins(
        &self,
        p: &records::Pad,
        part: usize,
        net: Net,
    ) -> ([Option<Nm>; 2], Option<Nm>) {
        let subject = self.pad_subject(p, part, net);
        let rule = |kind| self.rules.about(kind, &subject, &self.classes);
        let tented = p.head.tented();
        let mask = match p.mask {
            Expansion::None => [None, None],
            Expansion::Manual(v) => [Some(v), Some(v)],
            Expansion::Rule => match rule("SolderMaskExpansion") {
                Some(r) => {
                    let grow = r.props.length("EXPANSION").unwrap_or(self.board.mask_margin);
                    let grow = if r.props.yes("SOLDERMASKFROMHOLE") && p.hole > 0 {
                        // Measured from the hole, whose size the pad does not have on every side.
                        (p.hole - p.layers[0].size.x.min(p.layers[0].size.y)) / 2 + grow
                    } else {
                        grow
                    };
                    let covered = |k| r.props.yes(k);
                    [
                        (!covered("ISTENTINGTOP")).then_some(grow),
                        (!covered("ISTENTINGBOTTOM")).then_some(grow),
                    ]
                }
                None => [Some(self.board.mask_margin); 2],
            },
        };
        let mask = [mask[0].filter(|_| !tented.0), mask[1].filter(|_| !tented.1)];
        let paste = match p.paste {
            Expansion::None => None,
            Expansion::Manual(v) => Some(v),
            Expansion::Rule => {
                let r = rule("PasteMaskExpansion").and_then(|r| r.props.length("EXPANSION"));
                Some(r.unwrap_or(self.board.paste_margin))
            }
        };
        // An opening that shrinks to nothing is none.
        let size = p.layers[0].size;
        let paste = paste.filter(|v| 2 * *v as i64 + size.x.min(size.y) as i64 > 0);
        (mask, paste)
    }

    /// How copper areas take in this pad, if not in the usual way.
    fn pad_connection(
        &self,
        p: &records::Pad,
        part: usize,
        net: Net,
    ) -> (Option<Connect>, Option<Thermal>) {
        if net == 0 {
            return (None, None);
        }
        let subject = self.pad_subject(p, part, net);
        let hole = p.hole > 0;
        let usual = self.zone_joint(hole);
        let rule = self
            .rules
            .of_kind("PolygonConnect")
            .filter(|r| r.scopes[1].is_all())
            .find(|r| r.scopes[0].holds(&subject, &self.classes) == Some(true));
        let own = rule.map_or(usual, |r| r.joint(hole));
        let connect = (own.connect != usual.connect).then_some(own.connect);
        let round =
            matches!(p.layers[0].shape, Shape::Round) && p.layers[0].size.x == p.layers[0].size.y;
        // Where nothing is said, spokes of round pads run at 45 degrees and those of others at 90.
        let turned = own.turned != round;
        let differs = own.gap != usual.gap || own.spoke != usual.spoke;
        let thermal = (own.connect == Connect::Thermal && (differs || turned)).then_some(Thermal {
            gap: own.gap,
            spoke: own.spoke,
            angle: Angle(if own.turned { 45.0 } else { 90.0 }),
        });
        (connect, thermal)
    }

    /// Openings of the paste stencil with their own shape.
    fn own_paste(&self, index: usize, pad: &Pad, l: Layer) -> Vec<Pad> {
        let top = l == Layer::F_PASTE;
        let one = |m: &&(bool, PadLayer)| m.0 == top;
        let make = |(_, m): &(bool, PadLayer)| Pad {
            number: String::new(),
            net: 0,
            layers: LayerSet::of(&[l]),
            copper: Stack::Same(copper(m, false)),
            position: pad.position + m.offset.rotated(pad.angle),
            mask_margin: None,
            // It is as large as it should be.
            paste_margin: (self.board.paste_margin != 0).then_some(0),
            connect: None,
            thermal: None,
            die_length: 0,
            die_delay: 0.0,
            ..pad.clone()
        };
        self.masks[&index].iter().filter(one).map(make).collect()
    }

    /// Reads the shapes for [`Self::own_paste`], by the number of the pad.
    pub fn read_masks(&mut self) {
        for p in &self.doc.masks {
            let Some(index) = p.int("PRIMITIVEINDEX").and_then(|i| usize::try_from(i).ok()) else {
                continue;
            };
            for i in 0.. {
                let key = |k: &str| format!("SPM{i}.{k}");
                let Some(on) = p.get(&key("LAYER")) else { break };
                let top = match on {
                    "TOPPASTE" => true,
                    "BOTTOMPASTE" => false,
                    other => {
                        let text = "Openings of a shape of their own on other layers than paste";
                        self.report.item(Level::Lost, text, other);
                        continue;
                    }
                };
                let raw = |k: &str| crate::props::nm(p.number(&key(k)).unwrap_or(0.0));
                let shape = p.text(&key("SHAPE"));
                let corner = (shape == "ROUNDEDRECTANGLE")
                    .then(|| p.int(&key("CRPCT")).unwrap_or(50).clamp(0, 100) as u8);
                let shape = match shape {
                    "RECTANGLE" | "RECTANGULAR" => Shape::Rect,
                    "OCTAGONAL" | "OCTAGON" => Shape::Octagon,
                    _ => Shape::Round,
                };
                let size = pt(raw("XSIZE"), raw("YSIZE"));
                let offset = pt(raw("XOFFSET"), -raw("YOFFSET"));
                if size.x > 0 && size.y > 0 {
                    let one = PadLayer { shape, size, offset, corner };
                    self.masks.entry(index).or_default().push((top, one));
                }
            }
        }
    }
}
