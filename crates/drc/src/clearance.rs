//! Copper that is too close to other copper or to a hole, or that touches it.

use crate::Kind;
use crate::numbers::pair;
use crate::report::{Broken, Report};
use crate::sheet::{Id, Pour, Sheet, Thing};
use crate::site::{EPSILON, Site};
use ecad_board::{Layer, LayerSet, NetId, Pad, PadStack, Track, Unconnected};
use ecad_connect::is_free_pad;
use ecad_finding::Finding;
use ecad_geom::{Nm, Pt, Rect, pt};
use ecad_poly::{Segment, edges};
use ecad_rules::{self as rules, Item, Limit};
use ecad_sexpr::NodeId;
use ecad_shape::{Hit, Shape, crossing, nearest_points};
use std::collections::HashMap;

pub(crate) fn clearances(site: &Site) -> Vec<Finding<Kind>> {
    let reach = site.rules.worst_clearance(site.board);
    if reach <= 0 {
        return Vec::new();
    }
    let claimed = claimed_pads(site);
    let mut found = Vec::new();
    for sheet in &site.sheets {
        found.extend(site.each(&sheet.things, |report, one| {
            Check { report, sheet, reach, claimed: &claimed }.thing(one);
        }));
        found.extend(site.each(&sheet.pours, |report, a| {
            let later = sheet.pours.iter().skip_while(|b| !std::ptr::eq(*b, a)).skip(1);
            let mut check = Check { report, sheet, reach, claimed: &claimed };
            later.for_each(|b| check.pours(a, b));
        }));
    }
    found
}

/// Pads that a part leaves open take the net of a track that leads there: of the one with the
/// lowest id if there are several.
fn claimed_pads(site: &Site) -> HashMap<NodeId, NetId> {
    let mut claims: HashMap<NodeId, (Id, NetId)> = HashMap::new();
    for sheet in &site.sheets {
        for pad in sheet.things.iter().filter(|t| t.pad().is_some_and(|p| is_free_pad(site.board, p))) {
            let near = sheet.near(pad, 0).filter(|t| is_track(t) && t.net != pad.net);
            for track in near.filter(|t| pad.shape.touches(&t.shape, 0)) {
                let claim = (track.id, track.net.unwrap_or_default());
                let Some(node) = pad.item.node() else { continue };
                claims.entry(node).and_modify(|c| *c = claim.min(*c)).or_insert(claim);
            }
        }
    }
    claims.into_iter().map(|(pad, c)| (pad, c.1)).collect()
}

fn is_track(t: &Thing) -> bool {
    matches!(t.item, Item::Track(_) | Item::Via(_))
}

/// The checks of one item on one layer.
struct Check<'r, 's, 'a> {
    report: &'r mut Report<'s, 'a>,
    sheet: &'s Sheet<'a>,
    /// Nothing asks for more distance than this.
    reach: Nm,
    claimed: &'r HashMap<NodeId, NetId>,
}

impl<'s, 'a> Check<'_, 's, 'a> {
    fn layer(&self) -> Layer {
        self.sheet.layer
    }

    fn site(&self) -> &'s Site<'a> {
        self.report.site
    }

    fn thing(&mut self, one: &'s Thing<'a>) {
        let sheet = self.sheet;
        let near = || sheet.near(one, self.reach).filter(|t| self.site().matter(one.item, t.item));
        let touches = |t: &&Thing<'a>| {
            let hole = || t.pad().and_then(|_| t.hole(self.site(), self.layer()));
            one.shape.touches(&t.shape, self.reach) || hole().is_some_and(|h| one.shape.touches(&h, self.reach))
        };
        match one.item {
            Item::Track(_) | Item::Via(_) => {
                let near = near().filter(|t| self.starts_at_track(one, t)).filter(touches);
                near.collect::<Vec<_>>().into_iter().for_each(|t| self.pair(one, t));
            }
            // On some layers a pad has only a hole. Others check that when it is their turn.
            Item::Pad(_, p) if p.layers.contains(self.layer()) => {
                let near = near().filter(|t| self.starts_at_pad(one, t)).filter(touches);
                near.collect::<Vec<_>>().into_iter().for_each(|t| self.pads(one, t));
            }
            Item::Shape(..) | Item::Barcode(..) => {
                let near = near().filter(|t| starts_at_drawing(one, t)).filter(touches);
                near.collect::<Vec<_>>().into_iter().for_each(|t| self.pair(one, t));
            }
            _ => {}
        }
        self.zones(one);
    }

    /// Whether a pair is checked when it is the turn of a track or via.
    fn starts_at_track(&self, one: &Thing<'a>, other: &Thing<'a>) -> bool {
        let is_claimed = || other.item.node().is_some_and(|n| self.claimed.get(&n).copied() == one.net);
        !(one.net == other.net
            || is_track(other) && one.id > other.id
            || self.is_repeated(one.item, other.item)
            || other.pad().is_some() && is_claimed())
    }

    fn starts_at_pad(&self, one: &Thing<'a>, other: &Thing<'a>) -> bool {
        match other.item {
            Item::Pad(_, q) => {
                let is_first = one.id < other.id || !q.layers.contains(self.layer());
                is_first && !self.is_repeated(one.item, other.item)
            }
            // Tracks and drawings check pads when it is their turn.
            Item::Track(_) | Item::Via(_) | Item::Shape(..) | Item::Barcode(..) => false,
            _ => true,
        }
    }

    /// Whether two holes with copper around them look the same on a layer that comes before.
    fn is_repeated(&self, a: Item<'a>, b: Item<'a>) -> bool {
        let (Some((of_a, is_same_a, rule_a)), Some((of_b, is_same_b, rule_b))) = (stack(a), stack(b)) else {
            return false;
        };
        let copper = self.site().copper;
        let shared = of_a & of_b & copper;
        let before = |l: &Layer| l.index() < self.layer().index();
        if shared.is_empty() {
            // One of them only has a hole.
            return (of_a & copper).iter().any(|l| before(&l));
        }
        let is_same = [is_same_a, is_same_b] == [Some(true); 2];
        if is_same && [rule_a, rule_b] == [&Unconnected::Keep; 2] {
            return shared.iter().any(|l| before(&l));
        }
        if self.layer().is_outer_copper() || is_same_a.is_none() || is_same_b.is_none() {
            return false;
        }
        let are_pads = matches!((a, b), (Item::Pad(..), Item::Pad(..)));
        let is_alike = |l: &Layer| !l.is_outer_copper() || (is_same && are_pads);
        let has = |l: Layer| [a, b].map(|i| self.site().outlines.has_copper(i, l));
        shared.iter().filter(before).filter(is_alike).any(|l| has(l) == has(self.layer()))
    }

    /// Any two things but two pads.
    fn pair(&mut self, one: &Thing<'a>, other: &Thing<'a>) {
        let (site, layer) = (self.site(), self.layer());
        // Where there is no copper, the hole counts, as wide as it is there.
        let hole = if other.has_copper { None } else { other.hole(site, layer) };
        let mut sides = [(one, &one.shape), (other, hole.as_ref().unwrap_or(&other.shape))];
        if one.id > other.id {
            sides.reverse();
        }
        let [(a, a_shape), (b, b_shape)] = sides;
        let items = [a.item, b.item];
        if one.net != other.net
            && !other.is_bare_hole()
            && let Some(limit) = self.limit(rules::Kind::Clearance, a, b.item)
            && limit.min() > 0
        {
            let line = |t: &Track| Segment { a: t.start, b: t.end };
            if let [Item::Track(s), Item::Track(t)] = items
                && s.arc().is_none()
                && t.arc().is_none()
                && let Some(at) = crossing(&line(s), &line(t))
            {
                self.report.add(Kind::TracksCrossing, Some(&limit), "", at, Some(layer), &items);
                return;
            }
            if let Some(hit) = a_shape.hit(b_shape, less(limit.min())) {
                let ties = |x: &Thing<'a>, y: &Thing<'a>| x.net.is_some_and(|n| self.is_tied(n, hit.at, y.item));
                if ties(a, b) || ties(b, a) {
                    // A net tie joins them on purpose.
                } else if hit.distance == 0 && b.net.is_some() && site.wants(Kind::ShortingItems) {
                    self.short(None, [a.net, b.net], hit.at, &items);
                } else {
                    self.too_close(Kind::Clearance, &limit, hit, &items);
                }
            }
        }
        if site.wants(Kind::HoleClearance) {
            self.hole(a, a_shape, b);
            self.hole(b, b_shape, a);
        }
    }

    /// Whether something is too close to the hole of another.
    fn hole(&mut self, one: &Thing<'a>, shape: &Shape, other: &Thing<'a>) {
        let Some(hole) = other.hole(self.site(), self.layer()) else { return };
        let r = hole.bounds();
        let center = pt((r.min.x + r.max.x) / 2, (r.min.y + r.max.y) / 2);
        if self.is_tied(other.net.unwrap_or(NetId::NONE), center, one.item) {
            return;
        }
        let Some(limit) = self.limit(rules::Kind::HoleClearance, other, one.item) else { return };
        // Nothing may lie in a hole, even if no distance is asked for.
        let Some(hit) = shape.hit(&hole, less(limit.min())) else { return };
        let items = [one.item, other.item];
        if limit.min() != 0 {
            self.too_close(Kind::HoleClearance, &limit, hit, &items);
            return;
        }
        let [none, _] = pair(0, hit.distance);
        let detail = format!("({} clearance {none}; actual < 0)", limit.title());
        self.report.add(Kind::HoleClearance, Some(&limit), &detail, hit.at, Some(self.layer()), &items);
    }

    /// A pad and another one, or a text.
    fn pads(&mut self, one: &Thing<'a>, other: &Thing<'a>) {
        let (site, layer) = (self.site(), self.layer());
        let Item::Pad(f, p) = one.item else { return };
        let is_same_part = other.item.footprint().is_some_and(|g| g.node == f.node);
        let mate = other.pad().filter(|_| is_same_part);
        let is_tied = mate.is_some_and(|q| site.rules.tied_pads(f, p).iter().any(|t| t.node == q.node));
        let tests_copper = !is_tied && !one.is_bare_hole() && !other.is_bare_hole();
        let nets = [one.net, other.net].map(Option::unwrap_or_default);
        let is_same_net = nets[0] == nets[1] && nets[0] != NetId::NONE;
        let items = [one.item, other.item];
        if is_same_net {
            return;
        }
        if let Some(q) = mate.filter(|q| q.number == p.number && !p.number.is_empty()) {
            // Pads with the same number are one pin.
            let is_open = |n: NetId| short_name(site.net_name(n)).starts_with("unconnected-(");
            if tests_copper && nets[0] != NetId::NONE && !nets.into_iter().all(is_open) {
                self.short(None, [one.net, other.net], q.position, &items);
            }
            return;
        }
        if tests_copper
            && let Some(limit) = self.limit(rules::Kind::Clearance, one, other.item)
            && limit.min() > 0
            && let Some(hit) = one.shape.hit(&other.shape, less(limit.min()))
            && !self.is_tied(p.net, hit.at, other.item)
        {
            if hit.distance == 0 && !nets.contains(&NetId::NONE) && site.wants(Kind::ShortingItems) {
                self.short(None, [one.net, other.net], hit.at, &items);
            } else {
                self.too_close(Kind::Clearance, &limit, hit, &items);
            }
            return;
        }
        if other.pad().is_none() || !(one.item.has_hole() || other.item.has_hole()) {
            return;
        }
        let limit = self.limit(rules::Kind::HoleClearance, one, other.item);
        let Some(limit) = limit.filter(|l| l.min() > 0) else { return };
        for (a, b) in [(one, other), (other, one)] {
            if a.has_copper
                && let Some(hole) = b.hole(site, layer)
                && let Some(hit) = a.shape.hit(&hole, less(limit.min()))
            {
                self.too_close(Kind::HoleClearance, &limit, hit, &[a.item, b.item]);
                return;
            }
        }
    }

    /// Everything about the zones around a thing.
    fn zones(&mut self, one: &Thing<'a>) {
        let pours = &self.sheet.pours;
        let near = one.bounds.grown(self.reach);
        let near = pours.iter().filter(|p| p.bounds.touches(&near));
        match one.item {
            Item::Text(_, t) if t.knockout => {
                let near: Vec<&Pour> = near.collect();
                self.knockout(one, &near);
            }
            // Tables are checked as a whole.
            _ if one.is_cell => {}
            _ => near.for_each(|p| self.zone(one, p)),
        }
    }

    fn zone(&mut self, one: &Thing<'a>, pour: &Pour<'a>) {
        let site = self.site();
        if pour.net != NetId::NONE && (one.net == Some(pour.net) || self.leads_to(one, pour)) {
            return;
        }
        let items = [one.item, pour.zone];
        if !one.is_bare_hole()
            && pour.touches(&one.shape, self.reach)
            && let Some(limit) = self.limit(rules::Kind::Clearance, one, pour.zone)
            && limit.min() > 0
            && let Some(hit) = pour.hit(&one.shape, less(limit.min()))
        {
            self.too_close(Kind::Clearance, &limit, hit, &items);
        }
        if let Some(hole) = one.hole(site, self.layer())
            && pour.touches(&hole, self.reach)
            && let Some(limit) = self.limit(rules::Kind::HoleClearance, one, pour.zone)
            && limit.min() > 0
            && let Some(hit) = pour.hit(&hole, less(limit.min()))
        {
            self.too_close(Kind::HoleClearance, &limit, hit, &items);
        }
    }

    /// Whether a drawing of a net tie touches a pad of the zone's net, or one tied to it.
    fn leads_to(&self, one: &Thing<'a>, pour: &Pour<'a>) -> bool {
        let (Item::Shape(Some(f), _) | Item::TextBox(Some(f), _)) = one.item else { return false };
        if self.site().rules.net_ties(f).is_empty() {
            return false;
        }
        let of_net = f.pads.iter().filter(|p| p.net == pour.net);
        let mut allowed = of_net.flat_map(|p| std::iter::once(p).chain(self.site().rules.tied_pads(f, p)));
        allowed.any(|p| p.layers.contains(self.layer()) && self.pad_shape(Item::Pad(f, p)).touches(&one.shape, 0))
    }

    fn pad_shape(&self, pad: Item<'a>) -> Shape {
        self.site().outlines.shape(pad, self.layer())
    }

    /// Knocked out texts are mostly part of a zone. They only must not join two.
    fn knockout(&mut self, text: &Thing<'a>, near: &[&Pour<'a>]) {
        let own = near.iter().find(|p| p.touches(&text.shape, 0)).map(|p| p.net);
        for pour in near.iter().filter(|p| Some(p.net) != own) {
            let items = [text.item, pour.zone];
            let Some(limit) = self.limit(rules::Kind::Clearance, text, pour.zone) else { continue };
            let Some(hit) = pour.hit(&text.shape, less(limit.min())) else { continue };
            if hit.distance == 0 && own.is_some() && self.site().wants(Kind::ShortingItems) {
                self.short(Some(&limit), [own, Some(pour.net)], hit.at, &items);
            } else {
                self.too_close(Kind::Clearance, &limit, hit, &items);
            }
        }
    }

    /// Two zones on the same layer.
    fn pours(&mut self, a: &Pour<'a>, b: &Pour<'a>) {
        if !a.bounds.touches(&b.bounds.grown(self.reach)) {
            return;
        }
        if a.is_teardrop || b.is_teardrop {
            // Teardrops count as tracks.
            let (one, other) = if a.is_teardrop { (a, b) } else { (b, a) };
            self.zone(&one.thing(self.site().board), other);
            return;
        }
        if a.net == b.net {
            return;
        }
        let limit = self.site().check.eval(rules::Kind::Clearance, a.zone, Some(b.zone), Some(self.layer()));
        let Some(limit) = limit else { return };
        if limit.severity() != rules::Severity::Ignore
            && limit.min() > 0
            && let Some(hit) = between(a, b, limit.min())
        {
            self.too_close(Kind::Clearance, &limit, hit, &[a.zone, b.zone]);
        }
    }

    /// What the rules ask for, unless nobody wants to know.
    fn limit(&self, kind: rules::Kind, a: &Thing<'a>, b: Item<'a>) -> Option<Limit<'a>> {
        let limit = self.site().check.eval(kind, a.item, Some(b), Some(self.layer()))?;
        (limit.severity() != rules::Severity::Ignore).then_some(limit)
    }

    /// Whether copper of a net meets a footprint in a pad that is made to join nets.
    fn is_tied(&self, net: NetId, at: Pt, item: Item<'a>) -> bool {
        let Some(f) = item.footprint().filter(|f| !self.site().rules.net_ties(f).is_empty()) else { return false };
        let is_in_tie = |p: &&Pad| p.net == net && !self.site().rules.tied_pads(f, p).is_empty();
        let point = Shape::track(at, at, 0);
        f.pads.iter().filter(is_in_tie).any(|p| self.pad_shape(Item::Pad(f, p)).touches(&point, EPSILON))
    }

    fn short(&mut self, limit: Option<&Limit>, nets: [Option<NetId>; 2], at: Pt, items: &[Item<'a>]) {
        let name = |n: Option<NetId>| match n.unwrap_or_default() {
            NetId::NONE => "<no net>",
            n => self.site().net_name(n),
        };
        let detail = format!("(nets {} and {})", name(nets[0]), name(nets[1]));
        self.report.add(Kind::ShortingItems, limit, &detail, at, Some(self.layer()), items);
    }

    fn too_close(&mut self, kind: Kind, limit: &Limit, hit: Hit, items: &[Item<'a>]) {
        let (wanted, actual) = (limit.min(), hit.distance);
        let size = Broken { source: &limit.title(), name: "clearance", wanted, actual, more: "" };
        self.report.add_size(kind, limit, size, hit.at, Some(self.layer()), items);
    }
}

/// Whether a pair is checked when it is the turn of a drawing.
fn starts_at_drawing(one: &Thing, other: &Thing) -> bool {
    let footprint = |t: &Thing| t.item.footprint().map(|f| f.node);
    let is_same_part = footprint(one).is_some() && footprint(one) == footprint(other);
    let is_same_net = one.net == other.net && one.net.is_some_and(|n| n != NetId::NONE);
    match other.item {
        Item::Track(_) | Item::Via(_) => false,
        Item::Shape(..) if matches!(one.item, Item::Shape(..)) && is_same_part => false,
        Item::Shape(..) | Item::Barcode(..) => !is_same_net && one.id < other.id,
        _ => !is_same_net,
    }
}

/// For pads and vias: their layers, whether they have the same size on all or on all inner layers
/// (`None` if not), and when their copper goes away.
fn stack(item: Item<'_>) -> Option<(LayerSet, Option<bool>, &Unconnected)> {
    Some(match item {
        Item::Pad(_, p) => {
            let is_same = match p.stack {
                PadStack::Same(_) => Some(true),
                PadStack::FrontInnerBack { .. } => Some(false),
                PadStack::Custom(_) => None,
            };
            (p.layers, is_same, &p.unconnected)
        }
        Item::Via(v) => {
            let has_inner = v.sizes().iter().any(|s| s.0 == LayerSet::INNER_COPPER);
            let is_same = if v.sizes().is_empty() { Some(true) } else { has_inner.then_some(false) };
            (v.layers(), is_same, &v.unconnected)
        }
        _ => return None,
    })
}

fn less(clearance: Nm) -> Nm {
    (clearance - EPSILON).max(0)
}

fn short_name(net: &str) -> &str {
    net.rsplit('/').next().unwrap_or(net)
}

/// Where two zones are closest, if that is closer than `clearance`.
fn between(a: &Pour, b: &Pour, clearance: Nm) -> Option<Hit> {
    let mut best: Option<(i64, Pt)> = None;
    for (p, q) in a.parts.iter().flat_map(|p| b.parts.iter().map(move |q| (p, q))) {
        if !p.bounds().touches(&q.bounds().grown(clearance)) {
            continue;
        }
        let count = |a: &ecad_shape::Area| a.polygons().rings().map(|r| r.len()).sum::<usize>();
        let (few, many) = if count(p) <= count(q) { (p, q) } else { (q, p) };
        let near = many.bounds().grown(clearance);
        for e in few.polygons().rings().flat_map(|r| edges(r)) {
            let bounds = Rect::of([e.a, e.b]);
            if !bounds.touches(&near) {
                continue;
            }
            for o in many.edges_near(&bounds, clearance) {
                let (at, _, distance) = nearest_points(&e, &o);
                if best.is_none_or(|b| distance < b.0) {
                    best = Some((distance, at));
                }
            }
        }
    }
    let best = best.map(|(d, at)| Hit { distance: ((d as f64).sqrt() + 0.5).floor() as Nm, at });
    best.filter(|h| h.distance < clearance).or_else(|| nested(a, b)).or_else(|| nested(b, a))
}

/// A corner of a zone that lies as a whole in the copper of another.
fn nested(inner: &Pour, outer: &Pour) -> Option<Hit> {
    let corners = inner.parts.iter().filter_map(|p| p.polygons().polygons.first()?.outline.first());
    let at = corners.copied().find(|&at| outer.parts.iter().any(|o| o.contains(at)))?;
    Some(Hit { distance: 0, at })
}
