//! Where there is room for new copper.

use crate::picture::Piece;
use ecad_board::{Board, Layer, LayerSet, NetId};
use ecad_geom::{MM, Nm, Pt, Rect};
use ecad_poly::{PolySet, Segment, edges};
use ecad_rules::{Rules, Size};
use ecad_shape::item::pad_copper;
use ecad_shape::polygon::outline;
use ecad_shape::{Area, Shape, Tree};
use std::f64::consts::TAU;

/// The sizes that a net's class gives.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Sizes {
    pub clearance: Nm,
    pub width: Nm,
    pub pair_width: Nm,
    pub pair_gap: Nm,
    pub via: Nm,
    pub drill: Nm,
}

struct Thing {
    shape: Shape,
    layers: LayerSet,
    net: NetId,
    clearance: Nm,
    /// Where vias do not go, even on the same net.
    is_pad: bool,
    /// By its place on the board.
    part: Option<u32>,
    hole: Option<(Pt, Nm)>,
}

/// Something that is in the way of a track.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Block {
    /// By its place on the board.
    Part(u32),
    Net(NetId),
    Edge,
    KeepOut,
}

/// An area without tracks or vias.
struct Ban {
    area: Area,
    layers: LayerSet,
    tracks: bool,
    vias: bool,
}

pub struct Room {
    things: Vec<Thing>,
    tree: Tree,
    bans: Vec<Ban>,
    inside: Area,
    between_holes: Nm,
    largest_clearance: Nm,
    /// By net.
    sizes: Vec<Sizes>,
}

/// How far a curve may be off.
const ERROR: Nm = 5000;

impl Room {
    pub fn of(board: &Board, rules: &Rules, inside: PolySet) -> Room {
        let setup = &rules.settings.setup;
        let sizes = |net: NetId| {
            let class = rules.net_class(net);
            let get = |size: Size, least: Nm| class.get(size).unwrap_or(0).max(least);
            Sizes {
                clearance: get(Size::Clearance, setup.clearance),
                width: get(Size::TrackWidth, setup.track_width),
                pair_width: get(Size::PairWidth, setup.track_width),
                pair_gap: get(Size::PairGap, setup.clearance),
                via: get(Size::ViaDiameter, setup.via_diameter),
                drill: get(Size::ViaDrill, setup.hole_size),
            }
        };
        let sizes: Vec<Sizes> = (0..board.nets.len() as u32).map(|i| sizes(NetId(i))).collect();
        let clearance =
            |net: NetId| sizes.get(net.0 as usize).map_or(setup.clearance, |s| s.clearance);
        let mut things = Vec::new();
        for t in &board.tracks {
            let layers = LayerSet::of(&[t.layer]);
            let shape = t
                .arc()
                .map_or_else(|| Shape::track(t.start, t.end, t.width), |a| Shape::arc(a, t.width));
            things.push(Thing {
                shape,
                layers,
                net: t.net,
                clearance: clearance(t.net),
                is_pad: false,
                part: None,
                hole: None,
            });
        }
        for v in &board.vias {
            let radius = v.size_on(v.top).max(v.size_on(v.bottom)) / 2;
            let shape = Shape::Circle { center: v.position, radius };
            let hole = Some((v.position, v.drill));
            things.push(Thing {
                shape,
                layers: v.layers(),
                net: v.net,
                clearance: clearance(v.net),
                is_pad: false,
                part: None,
                hole,
            });
        }
        let pads = board.footprints.iter().enumerate();
        for (part, p) in pads.flat_map(|(i, f)| f.pads.iter().map(move |p| (i, p))) {
            let layers = p.layers & LayerSet::ALL_COPPER;
            let hole = p.drill.map(|d| (p.position, d.size.x.max(d.size.y)));
            let Some(first) = board
                .layers
                .iter()
                .map(|l| l.layer)
                .find(|&l| layers.contains(l))
                .or(hole.map(|_| Layer::F_CU))
            else {
                continue;
            };
            let layers = if hole.is_some() { LayerSet::ALL_COPPER } else { layers };
            let shape = Shape::Group(pad_copper(p, p.stack.on(first), ERROR));
            let clearance = p.clearance.unwrap_or(0).max(clearance(p.net));
            things.push(Thing {
                shape,
                layers,
                net: p.net,
                clearance,
                is_pad: true,
                part: Some(part as u32),
                hole,
            });
        }
        let brim = inside.rings().flat_map(|r| edges(r)).map(|Segment { a, b }| Thing {
            shape: Shape::track(a, b, 0),
            layers: LayerSet::ALL_COPPER,
            net: NetId::NONE,
            clearance: setup.edge_clearance.max(0),
            is_pad: true,
            part: None,
            hole: None,
        });
        things.extend(brim);
        let bans = board.zones.iter().filter_map(|z| {
            let k = z.keepout.as_ref().filter(|k| k.tracks || k.vias)?;
            Some(Ban {
                area: outline(&z.outline).into(),
                layers: z.layers,
                tracks: k.tracks,
                vias: k.vias,
            })
        });
        let boxes: Vec<Rect> = things.iter().map(|t| t.shape.bounds()).collect();
        Room {
            tree: Tree::new(&boxes),
            bans: bans.collect(),
            inside: inside.into(),
            between_holes: setup.hole_to_hole.max(0),
            largest_clearance: things.iter().map(|t| t.clearance).max().unwrap_or(0),
            things,
            sizes,
        }
    }

    pub fn sizes(&self, net: NetId) -> &Sizes {
        &self.sizes[net.0 as usize]
    }

    pub fn is_inside(&self, p: Pt) -> bool {
        self.inside.contains(p)
    }

    /// Whether a track or via is joined to a pad of a part.
    pub fn is_tied(&self, part: u32) -> bool {
        let own = self.things.iter().filter(|t| t.part == Some(part) && t.net != NetId::NONE);
        own.into_iter().any(|pad| {
            let mut found = false;
            self.tree.visit(&pad.shape.bounds(), |i| {
                let t = &self.things[i];
                let is_there = !t.is_pad && t.net == pad.net && !(t.layers & pad.layers).is_empty();
                found = is_there && t.shape.touches(&pad.shape, 0);
                !found
            });
            found
        })
    }

    /// Whether new copper stays clear of all that is there and not of one of `nets`.
    fn is_free(
        &self,
        shape: &Shape,
        layers: LayerSet,
        nets: &[NetId],
        hole: Option<(Pt, Nm)>,
    ) -> bool {
        let own = nets.iter().map(|&n| self.sizes(n).clearance).max().unwrap_or(0);
        let reach = own.max(self.largest_clearance).max(self.between_holes);
        let mut free = true;
        self.tree.visit(&shape.bounds().grown(reach), |i| {
            let t = &self.things[i];
            if let (Some((a, d)), Some((b, e))) = (hole, t.hole)
                && a.distance(b) < f64::from((d + e) / 2 + self.between_holes)
            {
                free = false;
            }
            let is_own = t.net != NetId::NONE && nets.contains(&t.net);
            if (t.layers & layers).is_empty() || (is_own && !(t.is_pad && hole.is_some())) {
                return free;
            }
            let clearance = if is_own { 0 } else { t.clearance.max(own) };
            free &= !t.shape.touches(shape, clearance);
            free
        });
        let banned = |b: &Ban| {
            !(b.layers & layers).is_empty()
                && (if hole.is_some() { b.vias } else { b.tracks })
                && b.area.touches(shape, 0)
        };
        free && !self.bans.iter().any(banned)
    }

    /// Whether a piece of a track could be this wide. Copper of `nets` is not in its way.
    pub fn takes_width(&self, piece: &Piece, layer: Layer, width: Nm, nets: &[NetId]) -> bool {
        self.is_free(&Shape::track(piece.a, piece.b, width), LayerSet::of(&[layer]), nets, None)
    }

    /// What a track along a path would run into, each once, from its start on.
    pub fn blocks(&self, path: &[Pt], layer: Layer, width: Nm, nets: &[NetId]) -> Vec<Block> {
        let layers = LayerSet::of(&[layer]);
        let own = nets.iter().map(|&n| self.sizes(n).clearance).max().unwrap_or(0);
        let mut out = Vec::new();
        for w in path.windows(2) {
            let shape = Shape::track(w[0], w[1], width);
            let mut found: Vec<(f64, Block)> = Vec::new();
            self.tree.visit(&shape.bounds().grown(own.max(self.largest_clearance)), |i| {
                let t = &self.things[i];
                let is_own = t.net != NetId::NONE && nets.contains(&t.net);
                let is_there = !is_own && !(t.layers & layers).is_empty();
                if is_there && t.shape.touches(&shape, t.clearance.max(own)) {
                    let block = match (t.part, t.is_pad) {
                        (Some(part), _) => Block::Part(part),
                        (None, true) => Block::Edge,
                        (None, false) => Block::Net(t.net),
                    };
                    let b = t.shape.bounds();
                    let middle = crate::sheet::between(b.min, b.max, 0.5);
                    found.push((middle.distance(w[0]), block));
                }
                true
            });
            found.sort_by(|a, b| a.0.total_cmp(&b.0));
            let banned = |b: &&Ban| {
                b.tracks && !(b.layers & layers).is_empty() && b.area.touches(&shape, 0)
            };
            let bans = self.bans.iter().filter(banned).map(|_| Block::KeepOut);
            for block in found.into_iter().map(|f| f.1).chain(bans) {
                if !out.contains(&block) {
                    out.push(block);
                }
            }
        }
        out
    }

    /// The nearest place for a through via of a net, up to `limit` millimetres from a point, where
    /// `fits` holds as well.
    pub fn for_via(
        &self,
        net: NetId,
        near: Pt,
        limit: f64,
        fits: impl Fn(Pt) -> bool,
    ) -> Option<Pt> {
        let Sizes { via, drill, .. } = *self.sizes(net);
        let step = 0.1;
        let rings = (limit / step) as usize;
        for ring in 1..=rings {
            let radius = ring as f64 * step * f64::from(MM);
            let count = (ring * 4).clamp(8, 48);
            for i in 0..count {
                let angle = TAU * i as f64 / count as f64;
                let off = |v: f64| ((v * radius / 10_000.0).round() * 10_000.0) as Nm;
                let at = near + ecad_geom::pt(off(angle.cos()), off(angle.sin()));
                let shape = Shape::Circle { center: at, radius: via / 2 };
                if self.inside.contains(at)
                    && fits(at)
                    && self.is_free(&shape, LayerSet::ALL_COPPER, &[net], Some((at, drill)))
                {
                    return Some(at);
                }
            }
        }
        None
    }
}
