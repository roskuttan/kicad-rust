//! What is not connected as it should be: open connections, loose ends, lonely copper.

use crate::Kind;
use crate::describe::place;
use crate::site::{Site, halfway};
use ecad_board::{Layer, NetId, Pour, Track, Via};
use ecad_connect::{Part, is_real_pad};
use ecad_finding::Finding;
use ecad_geom::{Nm, Pt, round};
use ecad_rules::{self as rules, Item};
use ecad_shape::Shape;

fn item<'a>(site: &Site<'a>, part: Part) -> Item<'a> {
    match part {
        Part::Piece(i) => Item::Zone(None, &site.board.zones[site.network.pieces[i as usize].zone]),
        Part::Item(i) => site.network.contacts.items[i as usize].item,
    }
}

pub(crate) fn gaps(site: &Site) -> Vec<Finding<Kind>> {
    let gaps = site.network.gaps();
    site.each(&gaps, |report, gap| {
        let items = gap.ends.map(|e| item(site, e.part));
        report.add(Kind::UnconnectedItems, None, "", gap.ends[0].at, None, &items);
    })
}

/// The places of all tracks and vias among the items that conduct.
fn tracks(site: &Site) -> Vec<usize> {
    let items = site.network.contacts.items.iter().enumerate();
    items.filter(|(_, c)| matches!(c.item, Item::Track(_) | Item::Via(_))).map(|(i, _)| i).collect()
}

fn neighbours<'s, 'a>(site: &'s Site<'a>, i: usize) -> impl Iterator<Item = (usize, Item<'a>)> + use<'s, 'a> {
    let contacts = &site.network.contacts;
    contacts.links[i].iter().map(|&j| (j as usize, contacts.items[j as usize].item))
}

/// Tracks with an end that leads nowhere, and vias that join nothing.
pub(crate) fn loose(site: &Site) -> Vec<Finding<Kind>> {
    site.each(&tracks(site), |report, &i| match site.network.contacts.items[i].item {
        Item::Track(t) => {
            if let Some(at) = loose_end(site, i, t) {
                report.add(Kind::TrackDangling, None, "", at, Some(t.layer), &[Item::Track(t)]);
            }
        }
        Item::Via(v) if is_loose(site, i, v) => {
            let item = Item::Via(v);
            let limit = site.check.eval(rules::Kind::ViaDangling, item, None, Some(v.top));
            report.add(Kind::ViaDangling, limit.as_ref(), "", v.position, Some(v.top), &[item]);
        }
        _ => {}
    })
}

/// The end of a track where nothing else is.
fn loose_end(site: &Site, i: usize, t: &Track) -> Option<Pt> {
    let network = &site.network;
    let reach = round(t.width as f64 / 2.0);
    let ends = [t.start, t.end];
    let mut held = [false; 2];
    let mut zones: Vec<usize> = network.around[i].iter().map(|&p| network.pieces[p as usize].zone).collect();
    zones.dedup();
    for zone in zones {
        let first = network.pieces.partition_point(|p| p.zone < zone);
        let pieces = network.pieces[first..].iter().take_while(|p| p.zone == zone);
        let pieces: Vec<_> = pieces.filter(|p| p.layer == t.layer).collect();
        let hits = ends.map(|center| {
            let end = Shape::Circle { center, radius: reach };
            pieces.iter().any(|p| p.copper.touches(&end, 0))
        });
        if hits == [true; 2] {
            return None;
        }
        (0..2).for_each(|e| held[e] |= hits[e]);
    }
    for (_, item) in neighbours(site, i) {
        let shape = site.outlines.shape(item, t.layer);
        let hits = ends.map(|e| is_near(&shape, e, reach));
        if hits == [true; 2] {
            if matches!(item, Item::Pad(..) | Item::Via(_)) {
                return None;
            }
            // One thing cannot hold both ends, or short tracks at the end of others would count
            // as connected.
            let [start, end] = ends.map(|e| middle_distance(item, e));
            held[if start < end { 0 } else { 1 }] = true;
        } else {
            (0..2).for_each(|e| held[e] |= hits[e]);
        }
    }
    let loose = held.iter().position(|h| !h)?;
    Some(ends[loose])
}

fn is_near(shape: &Shape, p: Pt, distance: Nm) -> bool {
    match shape {
        // Arcs measure to points in their own way.
        Shape::Arc(a) => a.hit_point(p, distance).is_some(),
        other => other.touches(&Shape::track(p, p, 0), distance),
    }
}

/// How far a point is from the end of a track or from where something is.
fn middle_distance(item: Item, p: Pt) -> i64 {
    let to = |q: Pt| (q - p).vec().length() as i64;
    match item {
        Item::Track(t) => to(t.start).min(to(t.end)),
        other => to(place(other)),
    }
}

/// Whether a via has connections on less than two layers.
fn is_loose(site: &Site, i: usize, v: &Via) -> bool {
    let network = &site.network;
    let zones = network.around[i].iter().map(|&p| network.pieces[p as usize].layer.copper_depth());
    let items = network.contacts.links[i].iter().map(|&j| Some(network.contacts.items[j as usize].first_layer()));
    let mut layers = zones.chain(items);
    match layers.next() {
        None => v.net != NetId::NONE,
        Some(first) => layers.all(|l| l == first),
    }
}

/// Tracks that end in a via, but not in its middle, where no other track of the layer does.
pub(crate) fn off_center(site: &Site) -> Vec<Finding<Kind>> {
    site.each(&tracks(site), |report, &i| {
        let Item::Track(t) = site.network.contacts.items[i].item else { return };
        let off = |(j, item)| {
            let Item::Via(v) = item else { return None };
            let half = v.largest_size() as i128 / 2;
            let is_off = |e: &Pt| *e != v.position && e.distance_sq(v.position) <= half * half;
            let end = [t.start, t.end].into_iter().find(is_off)?;
            let is_centered = neighbours(site, j).any(|(_, other)| match other {
                Item::Track(o) => o.layer == t.layer && (o.start == v.position || o.end == v.position),
                _ => false,
            });
            (!is_centered).then(|| (site.id(item), end, item))
        };
        let first = neighbours(site, i).filter_map(off).min_by(|a, b| a.0.cmp(&b.0));
        if let Some((_, at, via)) = first {
            report.add(Kind::TrackNotCenteredOnVia, None, "", at, Some(t.layer), &[Item::Track(t), via]);
        }
    })
}

/// Tracks to a pad or via on a layer where its copper is drilled away.
pub(crate) fn drilled_away(site: &Site) -> Vec<Finding<Kind>> {
    site.each(&tracks(site), |report, &i| {
        let Item::Track(t) = site.network.contacts.items[i].item else { return };
        let is_drilled = |item: &Item| match item {
            Item::Pad(..) | Item::Via(_) => item.node().is_some_and(|n| site.machining().width(n, t.layer) > 0),
            _ => false,
        };
        let Some(hole) = neighbours(site, i).map(|n| n.1).find(is_drilled) else { return };
        let holds = |p: &Pt| {
            let point = Shape::Circle { center: *p, radius: 0 };
            let shapes = site.stack(hole).into_iter().map(|s| s.shape);
            shapes.into_iter().any(|l: Layer| site.outlines.shape_with(hole, l, true).touches(&point, 0))
        };
        let at = [t.start, t.end].into_iter().find(holds).unwrap_or_else(|| halfway(t));
        report.add(Kind::TrackOnPostMachinedLayer, None, "", at, Some(t.layer), &[Item::Track(t), hole]);
    })
}

/// Pieces of zones that no pad is connected to.
pub(crate) fn islands(site: &Site) -> Vec<Finding<Kind>> {
    let network = &site.network;
    let has_pad = |c: &Vec<Part>| {
        c.iter().any(|p| match p {
            Part::Item(i) => is_real_pad(site.board, &network.contacts.items[*i as usize]),
            Part::Piece(_) => false,
        })
    };
    let lonely: Vec<Vec<Part>> = network.clusters().into_iter().filter(|c| !has_pad(c)).collect();
    let pieces: Vec<u32> = lonely
        .iter()
        .flatten()
        .filter_map(|p| if let Part::Piece(i) = p { Some(*i) } else { None })
        .collect();
    site.each(&pieces, |report, &i| {
        let piece = &network.pieces[i as usize];
        let zone = &site.board.zones[piece.zone];
        let is_plain = zone.keepout.is_none() && zone.teardrop.is_none() && !matches!(zone.pour, Pour::Thieving(_));
        if is_plain && zone.net != NetId::NONE {
            let at = piece.copper.polygons().rings().next().map_or(Pt::default(), |r| r[0]);
            report.add(Kind::IsolatedCopper, None, "", at, Some(piece.layer), &[Item::Zone(None, zone)]);
        }
    })
}
