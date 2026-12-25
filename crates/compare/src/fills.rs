//! Compares what is connected, and the copper of zones, with what the real KiCad says.
//!
//! `ecad-compare --fills [--saved DIR] BOARD...` needs a KiCad with `crates/compare/kicad-probe.patch`,
//! as `--rules` does.

use crate::probe::{Failure, Tallies, ask, count};
use ecad_board::{Board, NetId};
use ecad_connect::{Contacts, Joins, pieces, pieces_touch, settle_nets};
use ecad_rules::Item;
use ecad_shape::item::Outlines;
use std::collections::{BTreeSet, HashMap};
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
