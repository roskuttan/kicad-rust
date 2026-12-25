//! Openings in the solder mask that lay bare copper of two nets, so that solder can join them.

use crate::Kind;
use crate::report::Report;
use crate::sheet::{Pour, Thing, id_of, is_drawn};
use crate::site::{MOST, Site, middle};
use crate::sizes::is_ignored;
use ecad_board::{Footprint, Layer, LayerSet, NetId, Pad, PadKind, PadShape};
use ecad_connect::is_free_pad;
use ecad_finding::Finding;
use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_rules::{self as rules, Item};
use ecad_shape::{Shape, Tree};
use rayon::prelude::*;
use std::sync::atomic::Ordering::Relaxed;

/// What KiCad names as the rule behind these findings.
const RULE: &str = "board setup solder mask min width";

/// One side of the board.
struct Side<'s, 'a> {
    site: &'s Site<'a>,
    mask: Layer,
    copper: Layer,
    /// Everything that opens the mask. The flag tells openings that belong to no copper: they only
    /// matter if they lay bare two nets.
    openings: Vec<(&'s Thing<'a>, bool)>,
    tree: Tree,
    /// Copper that the mask covers, and holes without copper.
    covered: Vec<&'s Thing<'a>>,
    pours: &'s [Pour<'a>],
}

/// Something that lies in an opening.
#[derive(Clone, Copy)]
enum Bare<'s, 'a> {
    Thing(&'s Thing<'a>),
    Pour(&'s Pour<'a>),
}

/// What solder could join, with the opening if that belongs to neither.
struct Bridge<'s, 'a> {
    opening: Option<&'s Thing<'a>>,
    ends: [Bare<'s, 'a>; 2],
    layer: Layer,
}

pub(crate) fn bridges(site: &Site) -> Vec<Finding<Kind>> {
    let sides = [(Layer::F_MASK, Layer::F_CU), (Layer::B_MASK, Layer::B_CU)];
    let sides: Vec<Side> = sides.into_iter().map(|(mask, copper)| Side::new(site, mask, copper)).collect();
    let mut found = Vec::new();
    for side in &sides {
        let mut all = side.bridges();
        if all.len() > MOST {
            site.left_out.fetch_add(all.len() - MOST, Relaxed);
            all.truncate(MOST);
        }
        found.extend(site.each(&all, |report, b| side.report(report, b)));
    }
    found
}

impl<'s, 'a> Side<'s, 'a> {
    fn new(site: &'s Site<'a>, mask: Layer, copper: Layer) -> Side<'s, 'a> {
        let is_opening = |t: &&Thing| !matches!(t.item, Item::Zone(..)) && !is_bare_hole(t.item);
        let openings = site.prints(mask).iter().filter(is_opening).map(|t| (t, is_plain(site, t.item)));
        let openings: Vec<(&Thing, bool)> = openings.collect();
        let boxes: Vec<Rect> = openings.iter().map(|t| t.0.shape.bounds()).collect();
        let sheet = site.sheets.iter().find(|s| s.layer == copper);
        let is_covered = |t: &&Thing| {
            let is_hidden = !is_drawn(site.board, t.item, mask) || is_bare_hole(t.item);
            is_hidden && !t.is_cell && is_drawn(site.board, t.item, copper) && !is_plain(site, t.item)
        };
        let covered = sheet.iter().flat_map(|s| &s.things).filter(is_covered).collect();
        let pours = sheet.map_or(&[][..], |s| &s.pours);
        Side { site, mask, copper, openings, tree: Tree::new(&boxes), covered, pours }
    }

    fn bridges(&self) -> Vec<Bridge<'s, 'a>> {
        let (web, room) = (self.site.board.mask_min_width.max(0), self.site.setup.mask_to_copper.max(0));
        let near = |t: &Thing, reach: Nm| self.tree.find(&t.shape.bounds().grown(reach)).into_iter();
        let meets = |one: &Thing<'a>, layer: Layer, other: &Thing<'a>, reach: Nm| {
            self.may_join(one, other)
                && one.shape.touches(&other.shape, reach)
                && !self.is_allowed([(one, layer), (other, self.mask)])
        };
        // What a plain opening lays bare, or what others are joined to.
        let of_opening = |i: usize| {
            let (one, is_plain) = self.openings[i];
            let (mut bare, mut found) = (Vec::new(), Vec::new());
            for j in near(one, web) {
                let (other, other_is_plain) = self.openings[j];
                // Each pair once, but a plain opening asks for all that lies in it.
                if i == j || other_is_plain || i > j && !is_plain || !meets(one, self.mask, other, web) {
                    continue;
                }
                if is_plain {
                    bare.push(Bare::Thing(other));
                } else if self.is_bridge(one, other) {
                    found.push(Bridge::new([Bare::Thing(one), Bare::Thing(other)], self.mask));
                }
            }
            let bounds = one.shape.bounds().grown(room);
            let own_net = net_of(one.item).filter(|n| *n != NetId::NONE);
            let pours = self.pours.iter().filter(|p| p.bounds.touches(&bounds) && own_net != Some(p.net));
            for pour in pours.filter(|p| p.touches(&one.shape, room)) {
                match is_plain {
                    true => bare.push(Bare::Pour(pour)),
                    false => found.push(Bridge::new([Bare::Thing(one), Bare::Pour(pour)], self.copper)),
                }
            }
            (bare, found)
        };
        let of_openings = (0..self.openings.len()).into_par_iter().map(of_opening);
        let (mut bare, found): (Vec<_>, Vec<_>) = of_openings.unzip();
        let mut found: Vec<Bridge> = found.into_iter().flatten().collect();
        let of_covered = |t: &&'s Thing<'a>| {
            let near = near(t, room).filter(|&i| meets(t, self.copper, self.openings[i].0, room));
            near.map(|i| (i, *t)).collect::<Vec<_>>()
        };
        for (i, thing) in self.covered.par_iter().flat_map_iter(of_covered).collect::<Vec<_>>() {
            let (opening, is_plain) = self.openings[i];
            if is_plain {
                bare[i].push(Bare::Thing(thing));
            } else if self.is_bridge(thing, opening) {
                found.push(Bridge::new([Bare::Thing(thing), Bare::Thing(opening)], self.mask));
            }
        }
        let joined = self.openings.par_iter().zip(&bare).flat_map_iter(|(o, b)| self.joined_by(o.0, b));
        found.extend(joined.collect::<Vec<_>>());
        found
    }

    /// Whether solder on two things can matter at all.
    fn may_join(&self, one: &Thing<'a>, other: &Thing<'a>) -> bool {
        let nets = [one, other].map(|t| net_of(t.item));
        if nets[0] == nets[1] && nets[0].is_some_and(|n| n != NetId::NONE) {
            return false;
        }
        let parts = [one, other].map(|t| t.item.footprint());
        if let [Some(f), Some(g)] = parts
            && f.node == g.node
            && (self.site.setup.mask_bridges_in_footprints || allows_bridges(f))
        {
            return false;
        }
        if let (Item::Pad(f, p), Item::Pad(g, q)) = (one.item, other.item)
            && f.node == g.node
            && self.are_joined(f, p, q)
        {
            return false;
        }
        // Net ties may touch what they join.
        let ties = |t: &Thing, net: Option<NetId>| {
            let is_tie = t.item.footprint().is_some_and(|f| !self.site.rules.net_ties(f).is_empty());
            is_tie && net.is_none_or(|n| self.site.rules.joined_nets(t.item).contains(&n))
        };
        !ties(one, nets[1]) && !ties(other, nets[0])
    }

    /// Whether a rule says that nobody wants to know. It has to name both things, or a plain opening.
    fn is_allowed(&self, both: [(&Thing<'a>, Layer); 2]) -> bool {
        if !self.site.rules.has_custom(rules::Kind::BridgedMask) {
            return false;
        }
        let ignored = both.map(|(t, layer)| {
            let limit = self.site.check.eval(rules::Kind::BridgedMask, t.item, None, Some(layer));
            limit.is_some_and(|l| is_ignored(&l))
        });
        let is_plain = |i: usize| is_plain(self.site, both[i].0.item);
        ignored == [true; 2] || (0..2).any(|i| ignored[i] && is_plain(i))
    }

    /// One pin with several pads, or pads that a net tie joins.
    fn are_joined(&self, f: &'a Footprint, p: &Pad, q: &Pad) -> bool {
        (p.number == q.number && !p.number.is_empty())
            || self.site.rules.tied_pads(f, p).iter().any(|t| t.node == q.node)
    }

    /// Whether two things that solder can reach are a mistake.
    fn is_bridge(&self, one: &Thing<'a>, other: &Thing<'a>) -> bool {
        let is_open = |t: &Thing<'a>, net: Option<NetId>| {
            let Some(f) = t.item.footprint() else { return true };
            let tied = t.pad().map_or(Vec::new(), |p| self.site.rules.tied_pads(f, p));
            let is_tied = !tied.is_empty() && net.is_none_or(|n| tied.iter().any(|t| t.net == n));
            !allows_bridges(f) && !is_tied
        };
        is_open(one, net_of(other.item)) && is_open(other, net_of(one.item))
    }

    /// All pairs of different nets in a plain opening.
    fn joined_by(&self, opening: &'s Thing<'a>, bare: &[Bare<'s, 'a>]) -> Vec<Bridge<'s, 'a>> {
        let part = opening.item.footprint();
        if part.is_some_and(allows_bridges) {
            return Vec::new();
        }
        let has_copper = |b: &Bare| is_drawn(self.site.board, b.item(), self.copper);
        let net = |b: &Bare| net_of(b.item()).filter(|n| *n != NetId::NONE);
        let bare = bare.iter().filter(|b| has_copper(b)).filter_map(|b| Some((net(b)?, *b)));
        let bare: Vec<(NetId, Bare)> = bare.collect();
        let mut found = Vec::new();
        let mut left_out = 0;
        for (i, (net, one)) in bare.iter().enumerate() {
            for (_, other) in bare[i + 1..].iter().filter(|b| b.0 != *net) {
                if part.is_some_and(|f| self.is_meant(f, one.item(), other.item())) {
                    continue;
                }
                match found.len() < MOST {
                    true => found.push(Bridge { opening: Some(opening), ..Bridge::new([*one, *other], self.mask) }),
                    false => left_out += 1,
                }
            }
        }
        self.site.left_out.fetch_add(left_out, Relaxed);
        found
    }

    /// Whether an opening of a footprint is there for two of its own things.
    fn is_meant(&self, part: &Footprint, one: Item<'a>, other: Item<'a>) -> bool {
        if [one, other].iter().any(|i| i.footprint().is_none_or(|f| f.node != part.node)) {
            return false;
        }
        match (one, other) {
            (Item::Pad(f, p), Item::Pad(_, q)) => self.are_joined(f, p, q),
            (Item::Pad(..), Item::Shape(..)) | (Item::Shape(..), Item::Pad(..)) => true,
            _ => false,
        }
    }

    fn report(&self, report: &mut Report<'s, 'a>, bridge: &Bridge<'s, 'a>) {
        let mut ends = bridge.ends;
        ends.sort_by_key(|e| id_of(self.site.board, e.item()));
        let shapes = ends.map(|e| self.site.outlines.shape(e.item(), self.copper));
        let at = halfway_between(&shapes[0], &shapes[1]);
        let items: Vec<Item> = bridge.opening.iter().map(|o| o.item).chain(ends.map(|e| e.item())).collect();
        if let Some(f) = report.add(Kind::SolderMaskBridge, None, "", at, Some(bridge.layer), &items) {
            let side = if self.mask.is_back() { "Rear" } else { "Front" };
            f.message = format!("{side} solder mask aperture bridges items with different nets");
            f.rule = Some(RULE.to_owned());
        }
    }
}

impl<'s, 'a> Bridge<'s, 'a> {
    fn new(ends: [Bare<'s, 'a>; 2], layer: Layer) -> Bridge<'s, 'a> {
        Bridge { opening: None, ends, layer }
    }
}

impl<'a> Bare<'_, 'a> {
    fn item(&self) -> Item<'a> {
        match self {
            Bare::Thing(t) => t.item,
            Bare::Pour(p) => p.zone,
        }
    }
}

/// `None` for things that cannot conduct.
fn net_of(item: Item) -> Option<NetId> {
    match item {
        Item::Shape(_, s) if !s.layers.iter().any(Layer::is_copper) => None,
        _ => item.net(),
    }
}

fn allows_bridges(f: &Footprint) -> bool {
    f.has_attribute("allow_soldermask_bridges")
}

/// Whether an item belongs to no copper that could be joined to something.
fn is_plain(site: &Site, item: Item) -> bool {
    let is_free = matches!(item, Item::Pad(_, p) if is_free_pad(site.board, p));
    is_free || (item.layers(site.board) & LayerSet::ALL_COPPER).is_empty()
}

/// The middle of the shortest way between two shapes.
fn halfway_between(a: &Shape, b: &Shape) -> Pt {
    let (width, height) = a.bounds().union(b.bounds()).size();
    let reach = (width + height).min(i64::from(Nm::MAX / 4)) as Nm;
    let ends = [a.hit(b, reach), b.hit(a, reach)].into_iter().flatten().map(|h| h.at);
    middle(&Rect::of(ends))
}

/// Whether an item is a hole without copper that is as wide as its pad.
fn is_bare_hole(item: Item) -> bool {
    let Item::Pad(_, p) = item else { return false };
    let hole = p.drill.map_or(Pt::default(), |d| if d.slot { d.size } else { pt(d.size.x, d.size.x) });
    let is_as_wide = |layer: Layer| {
        let copper = p.stack.on(layer);
        let is_round = matches!(copper.shape, PadShape::Circle);
        copper.size.x <= hole.x && (is_round || matches!(copper.shape, PadShape::Oval) && copper.size.y <= hole.y)
    };
    p.kind == PadKind::Mechanical && [Layer::F_CU, Layer::B_CU].into_iter().all(is_as_wide)
}
