//! Pads that hang on fewer spokes of a zone than the rules ask for.

use crate::Kind;
use crate::site::{Site, between};
use crate::sizes::is_ignored;
use ecad_board::{Layer, NetId};
use ecad_connect::{Part, is_real_pad};
use ecad_finding::Finding;
use ecad_geom::{Nm, Pt, Rect};
use ecad_poly::{Fit, Ring, ring_contains};
use ecad_rules::{self as rules, Item, ZoneConnection};
use ecad_shape::item::own_spokes;
use ecad_shape::polygon::Curves;
use ecad_shape::{Shape, crossing};
use std::collections::{HashMap, HashSet};

/// How exactly curves are followed here.
const COARSE: Nm = 20_000;

/// Pieces of zones that no pad is connected to, by their place in the list.
pub(crate) fn lonely_pieces(site: &Site) -> Vec<u32> {
    let network = &site.network;
    let has_pad = |c: &Vec<Part>| {
        c.iter().any(|p| match p {
            Part::Item(i) => is_real_pad(site.board, &network.contacts.items[*i as usize]),
            Part::Piece(_) => false,
        })
    };
    let lonely = network.clusters().into_iter().filter(|c| !has_pad(c)).flatten();
    lonely.filter_map(|p| if let Part::Piece(i) = p { Some(i) } else { None }).collect()
}

/// The copper of a zone on a layer.
struct Poured<'a> {
    zone: Item<'a>,
    bounds: Rect,
    layer: Layer,
    pieces: Vec<u32>,
}

pub(crate) fn spokes(site: &Site) -> Vec<Finding<Kind>> {
    let network = &site.network;
    let mut poured: Vec<Poured> = Vec::new();
    for (i, piece) in network.pieces.iter().enumerate() {
        let zone = &site.board.zones[piece.zone];
        if zone.net == NetId::NONE || zone.teardrop.is_some() || zone.keepout.is_some() {
            continue;
        }
        let item = Item::Zone(None, zone);
        match poured.last_mut().filter(|p| p.zone.is(item) && p.layer == piece.layer) {
            Some(p) => p.pieces.push(i as u32),
            None => {
                let bounds = Rect::of(zone.outline.iter().flat_map(|c| c.points()).copied());
                poured.push(Poured { zone: item, bounds, layer: piece.layer, pieces: vec![i as u32] });
            }
        }
    }
    let mut by_net: HashMap<NetId, Vec<Poured>> = HashMap::new();
    for p in poured {
        let Item::Zone(_, zone) = p.zone else { continue };
        by_net.entry(zone.net).or_default().push(p);
    }
    // Copper that only one thing is connected to is not worth more than that thing.
    let lonely: HashSet<u32> = lonely_pieces(site).into_iter().collect();
    let is_dead_end = |i: u32| {
        network.touched[i as usize].len() + network.joined[i as usize].len() == 1 && !lonely.contains(&i)
    };
    let items = 0..network.contacts.items.len();
    let pads: Vec<usize> = items.filter(|&i| matches!(network.contacts.items[i].item, Item::Pad(..))).collect();
    site.each(&pads, |report, &i| {
        let item = network.contacts.items[i].item;
        let Item::Pad(f, p) = item else { return };
        for Poured { zone, bounds, layer, pieces } in by_net.get(&p.net).into_iter().flatten() {
            let (zone, layer) = (*zone, *layer);
            if !site.outlines.has_copper(item, layer)
                || !site.outlines.shape(item, layer).bounds().touches(bounds)
                || site.check.zone_connection(f, p, zone, layer).zone_connection != Some(ZoneConnection::Thermal)
            {
                continue;
            }
            let ask = |kind| site.check.eval(kind, item, Some(zone), Some(layer));
            let Some(limit) = ask(rules::Kind::MinResolvedSpokes).filter(|l| !is_ignored(l)) else { continue };
            let wanted = limit.min();
            if wanted <= 0 {
                continue;
            }
            // Halfway across the gap.
            let gap = ask(rules::Kind::ThermalGap).map_or(0, |l| l.min()) / 2;
            let around = Curves { max_error: COARSE, fit: Fit::Outside }.pad(p, p.stack.on(layer), gap);
            let Some(ring) = around.polygons.into_iter().next().map(|p| p.outline) else { continue };
            let (mut spokes, mut dead_ends, mut dead_end) = (0, 0, Pt::default());
            for &piece in pieces {
                let points = crossings(site, piece, &ring);
                if let [a, b, ..] = points[..] {
                    if is_dead_end(piece) {
                        dead_ends += points.len() / 2;
                        dead_end = between(a, b);
                    } else {
                        spokes += points.len() / 2;
                    }
                }
            }
            if spokes == 0 && dead_ends == 0 {
                continue;
            }
            let drawn = own_spokes(site.board, p, layer).len();
            let (wanted, name) = if drawn > 0 { (drawn, "custom") } else { (wanted as usize, "min") };
            if spokes >= wanted {
                continue;
            }
            if drawn == 0 {
                spokes += tracks(site, i, layer, &ring, pieces);
                if spokes == 0 {
                    (spokes, dead_ends) = (dead_ends, 0);
                }
                if spokes >= wanted {
                    continue;
                }
            }
            let on = site.rules.layer_name(layer);
            let (detail, at) = if dead_ends > 0 {
                (format!("(layer {on}; {dead_ends} spokes connected to isolated island)"), dead_end)
            } else {
                let source = limit.title();
                let detail = format!("(layer {on}; {source} {name} spoke count {wanted}; actual {spokes})");
                (detail, p.position)
            };
            report.add(Kind::StarvedThermal, Some(&limit), &detail, at, Some(layer), &[zone, item]);
        }
    })
}


/// Where the edge of a piece of copper crosses an outline.
fn crossings(site: &Site, piece: u32, ring: &Ring) -> Vec<Pt> {
    let copper = &site.network.pieces[piece as usize].copper;
    let mut sides: Vec<_> = ecad_poly::edges(ring).collect();
    sides.sort_by_key(|s| s.a.x.min(s.b.x));
    let mut found: Vec<Pt> = Vec::new();
    for edge in copper.edges_near(&Rect::of(ring.iter().copied()), 0) {
        for at in sides.iter().filter_map(|s| crossing(&edge, s)) {
            if !found.contains(&at) {
                found.push(at);
            }
        }
    }
    found
}

/// How many tracks and drawings lead from a pad into the copper of a zone.
fn tracks(site: &Site, pad: usize, layer: Layer, ring: &Ring, pieces: &[u32]) -> usize {
    let (network, contacts) = (&site.network, &site.network.contacts);
    let is_poured = |p: Pt| {
        let point = Shape::Circle { center: p, radius: 0 };
        pieces.iter().any(|&i| network.pieces[i as usize].copper.touches(&point, 0))
    };
    let leads_in = |ends: &[Pt]| {
        let inside = ends.iter().find(|p| ring_contains(ring, **p));
        inside.is_some_and(|p| ends.iter().any(|q| q != p && is_poured(*q)))
    };
    let tracks = contacts.links[pad].iter().filter(|&&j| match contacts.items[j as usize].item {
        Item::Track(t) if ring_contains(ring, t.start) => is_poured(t.end),
        Item::Track(t) => ring_contains(ring, t.end) && is_poured(t.start),
        Item::Via(v) => ring_contains(ring, v.position) && is_poured(v.position),
        _ => false,
    });
    // Everything that the pad is connected to without zones.
    let net = contacts.items[pad].net;
    let (mut seen, mut next) = (HashSet::from([pad as u32]), vec![pad as u32]);
    let mut drawings = 0;
    while let Some(i) = next.pop() {
        for &j in &contacts.links[i as usize] {
            let other = &contacts.items[j as usize];
            if other.net != net || !seen.insert(j) {
                continue;
            }
            next.push(j);
            let is_drawing = matches!(other.item, Item::Shape(_, s) if s.layers.contains(layer));
            drawings += (is_drawing && leads_in(&network.anchors(Part::Item(j)))) as usize;
        }
    }
    tracks.count() + drawings
}
