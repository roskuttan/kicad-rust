//! Compares what is connected, and the copper of zones, with what the real KiCad says.
//!
//! `ecad-compare --fills [--saved DIR] BOARD...` needs a KiCad with `crates/compare/kicad-probe.patch`,
//! as `--rules` does.

use crate::probe::{Failure, Tallies, ask, count};
use ecad_board::{Board, NetId, Pour};
use ecad_connect::{Contacts, Joins, pieces, pieces_touch, settle_nets};
use ecad_fill::{Poured, Refill};
use ecad_geom::{Pt, pt};
use ecad_poly::PolySet;
use ecad_rules::{Item, Rules};
use ecad_sexpr::NodeId;
use ecad_shape::{Places, item::Outlines};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

pub fn compare(file: &Path, saved: Option<&Path>) -> Result<Tallies, Failure> {
    let theirs = ask(file, saved, "ECAD_FILL", &[])?;
    let mut board = Board::open(file)?;
    let links = links(&board);
    settle_nets(&mut board);
    let mut all = Tallies::new();
    let nets = nets(&board);
    let mut names = HashMap::new();
    let mut linked = BTreeSet::new();
    for line in theirs.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        match f[..] {
            ["net", name, id, net] => {
                // Drawings are numbered together with texts, which our model keeps apart.
                let ours = if name.starts_with('d') { format!("d{id}") } else { name.to_owned() };
                if let Some(our_net) = nets.get(&ours) {
                    count(&mut all, "nets", our_net, net, || format!("{name} {id}"));
                } else if !net.is_empty() {
                    count(&mut all, "nets", "?", net, || format!("{name} {id}"));
                }
                names.insert(name.to_owned(), (ours, id.to_owned()));
            }
            ["link", a, b] => {
                let ours = |n: &str| names.get(n).map_or(n.to_owned(), |(n, _)| n.clone());
                let (a, b) = (ours(a), ours(b));
                linked.insert(if a < b { (a, b) } else { (b, a) });
            }
            _ => {}
        }
    }
    compare_fills(&board, &theirs, &mut all);
    for l in linked.union(&links) {
        let (ours, theirs) = (links.contains(l), linked.contains(l));
        count(&mut all, "connections", &ours.to_string(), &theirs.to_string(), || {
            let id = |n: &str| {
                let base = if n.starts_with('z') { n.split('.').next().unwrap_or(n) } else { n };
                names.get(base).map_or(String::new(), |(_, id)| id.clone())
            };
            format!("{} {} / {} {}", l.0, id(&l.0), l.1, id(&l.1))
        });
    }
    Ok(all)
}

/// The outline of a piece of copper: each point as its distance to the one before.
fn outline(points: &str) -> Vec<Pt> {
    let numbers: Vec<i32> = points.split_whitespace().filter_map(|n| n.parse().ok()).collect();
    let mut at = pt(0, 0);
    let steps = numbers.chunks_exact(2).map(|n| {
        at += pt(n[0], n[1]);
        at
    });
    steps.collect()
}

fn compare_fills(board: &Board, theirs: &str, all: &mut Tallies) {
    let mut joined = Vec::new();
    let mut copper: BTreeMap<(usize, u8), PolySet> = BTreeMap::new();
    let mut islands = Vec::new();
    for line in theirs.lines() {
        match line.split('\t').collect::<Vec<_>>()[..] {
            ["flash", name, layer, value] => joined.push((name, layer, value)),
            ["fill", zone, layer, piece, island, points] => {
                let (Ok(zone), Ok(layer)) = (zone.trim_start_matches('z').parse(), layer.parse()) else { continue };
                copper.entry((zone, layer)).or_default().push(outline(points));
                if island == "1" {
                    islands.push((zone, layer, piece.to_owned()));
                }
            }
            _ => {}
        }
    }
    let rules = Rules::load(board, &Places::new(board));
    let places = Places::with_rules(board, &rules);
    let outlines = Outlines::new(board, &rules);
    let ours = ecad_fill::pour(&outlines, &places, &rules);
    for f in &ours.fills {
        let zone = &board.zones[f.zone];
        let theirs = copper.remove(&(f.zone, f.layer.index() as u8)).unwrap_or_default();
        let kind = match zone.pour {
            _ if !f.layer.is_copper() => "fills without copper",
            Pour::Solid => "solid fills",
            Pour::Hatch(_) => "hatched fills",
            Pour::Thieving(_) => "thieving fills",
        };
        let describe = |set: &PolySet| {
            let points: usize = set.polygons.iter().map(|p| p.outline.len()).sum();
            format!("{} pieces, {points} points, {:.6} mm²", set.polygons.len(), set.area() / 1e12)
        };
        let is_same = f.copper.polygons == theirs.polygons;
        let (mine, kicads) = if is_same { Default::default() } else { (describe(&f.copper), describe(&theirs)) };
        let answer = if is_same { String::new() } else { format!("{kicads} ") };
        count(all, kind, &mine, &answer, || {
            let mut rest = f.copper.clone();
            rest.xor(&theirs);
            let far = rest.area() / 1e12;
            format!("zone {}:{} on {}, {far:.9} mm² apart", f.zone, f.layer.index(), f.layer.name())
        });
    }
    let ours_kept: Vec<_> = ours.fills.iter().flat_map(|f| f.islands.iter().map(move |i| (f.zone, f.layer.index() as u8, i.to_string()))).collect();
    for i in ours_kept.iter().chain(islands.iter().filter(|i| !ours_kept.contains(i))) {
        let (mine, theirs) = (ours_kept.contains(i), islands.contains(i));
        count(all, "islands kept", &mine.to_string(), &theirs.to_string(), || format!("zone {}:{} piece {}", i.0, i.1, i.2));
    }
    for ((zone, layer), set) in copper {
        count(all, "solid fills", "none", &format!("{} pieces", set.polygons.len()), || format!("zone {zone}:{layer}"));
    }
    check_storing(board, &ours, all);
    let nodes = holes(board);
    for (name, layer, value) in joined {
        let layer = layer.parse().ok().and_then(ecad_board::Layer::from_index);
        let (Some(layer), Some(&node)) = (layer, nodes.get(name)) else { continue };
        let join = ours.joins.of_hole(node);
        let mine = if join.copper.contains(layer) { "1" } else if join.none.contains(layer) { "2" } else { "0" };
        count(all, "joined holes", mine, value, || format!("{name} on {}", layer.name()));
    }
}

/// Copper that was put into a board and saved has to be the same when the file is opened again.
fn check_storing(board: &Board, ours: &Poured, all: &mut Tallies) {
    let refill = Refill::new(board, ours.clone());
    let mut filled = board.clone();
    let stored = filled.edit("Fill", |e| refill.store(e));
    let again = Board::parse(filled.doc.write(ecad_sexpr::Style::Normal));
    let (Ok(()), Ok(again)) = (stored, again) else {
        return count(all, "fills in the file", "cannot be stored", "", String::new);
    };
    let zones = board.zones.iter().zip(&again.zones);
    for (i, (before, after)) in zones.enumerate() {
        let new = refill.zones.iter().find(|(node, _)| *node == before.node);
        let is_same = match new {
            Some((_, fills)) => after.fill_pen == 0 && after.fills == *fills,
            None => after.fill_pen == before.fill_pen && after.fills == before.fills,
        };
        count(all, "fills in the file", if is_same { "" } else { "different" }, "", || format!("zone {i}"));
    }
    if board.can_have_zone_layers() {
        let (nodes, joins) = (holes(board), Joins::of(&again));
        for (name, node) in holes(&again) {
            let (is, wanted) = (joins.of_hole(node).copper, ours.joins.of_hole(nodes[&name]).copper);
            count(all, "joins in the file", &format!("{is:?}"), &format!("{wanted:?}"), || name);
        }
    }
}

/// KiCad's names for vias and pads.
fn holes(board: &Board) -> HashMap<String, NodeId> {
    let mut tracks: Vec<NodeId> = board.tracks.iter().map(|t| t.node).collect();
    tracks.extend(board.vias.iter().map(|v| v.node));
    tracks.sort_unstable();
    let mut out: HashMap<String, NodeId> =
        tracks.into_iter().enumerate().map(|(i, n)| (format!("t{i}"), n)).collect();
    for (i, f) in board.footprints.iter().enumerate() {
        out.extend(f.pads.iter().enumerate().map(|(k, p)| (format!("p{i}.{k}"), p.node)));
    }
    out
}

/// KiCad's names for tracks and vias, zones and pads count them in the order of the file.
fn name(board: &Board, item: Item<'_>, tracks: &mut usize) -> String {
    match item {
        Item::Track(_) | Item::Via(_) => {
            *tracks += 1;
            format!("t{}", *tracks - 1)
        }
        Item::Pad(f, p) => {
            let place = |at: Option<usize>| at.unwrap_or(usize::MAX);
            let footprint = board.footprints.iter().position(|g| std::ptr::eq(f, g));
            let pad = f.pads.iter().position(|q| std::ptr::eq(p, q));
            format!("p{}.{}", place(footprint), place(pad))
        }
        _ => format!("d{}", item.id(board).unwrap_or_default()),
    }
}

fn nets(board: &Board) -> HashMap<String, String> {
    let text = |n: NetId| board.nets[n.0 as usize].clone();
    let mut nets = HashMap::new();
    let mut tracks: Vec<_> = board.tracks.iter().map(|t| (t.node, t.net)).collect();
    tracks.extend(board.vias.iter().map(|v| (v.node, v.net)));
    tracks.sort_unstable();
    nets.extend(tracks.iter().enumerate().map(|(i, t)| (format!("t{i}"), text(t.1))));
    for (i, f) in board.footprints.iter().enumerate() {
        nets.extend(f.pads.iter().enumerate().map(|(k, p)| (format!("p{i}.{k}"), text(p.net))));
    }
    nets.extend(board.zones.iter().enumerate().map(|(i, z)| (format!("z{i}"), text(z.net))));
    let shapes = board.shapes.iter().map(|s| (Item::Shape(None, s).id(board), s.net));
    nets.extend(shapes.map(|(id, net)| (format!("d{}", id.unwrap_or_default()), text(net))));
    nets
}

fn links(board: &Board) -> BTreeSet<(String, String)> {
    let outlines = Outlines::without_rules(board, 5000);
    let contacts = Contacts::new(&outlines);
    let mut tracks = 0;
    let names: Vec<String> = contacts.items.iter().map(|c| name(board, c.item, &mut tracks)).collect();
    let mut out = BTreeSet::new();
    let mut add = |a: &String, b: &String| {
        let (a, b) = (a.clone(), b.clone());
        out.insert(if a < b { (a, b) } else { (b, a) });
    };
    for (i, links) in contacts.links.iter().enumerate() {
        links.iter().for_each(|&j| add(&names[i], &names[j as usize]));
    }
    let (pieces, joins) = (pieces(board), Joins::of(board));
    let called: Vec<String> =
        pieces.iter().map(|p| format!("z{}.{}.{}", p.zone, p.layer.index(), p.index)).collect();
    for (i, p) in pieces.iter().enumerate() {
        contacts.touched_by(p, &joins).iter().for_each(|&j| add(&called[i], &names[j as usize]));
        let later = (i + 1..pieces.len()).filter(|&j| pieces_touch(p, &pieces[j]));
        later.for_each(|j| add(&called[i], &called[j]));
    }
    out
}
