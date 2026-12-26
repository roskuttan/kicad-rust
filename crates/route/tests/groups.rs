//! Real boards, with groups of tracks laid once more, all at once.

use ecad_board::{Board, Layer, LayerSet, NetId};
use ecad_drc::Kind;
use ecad_geom::{Pt, Vec2};
use ecad_route::{Copper, Mode, Place, Pointer, Router, Settings, Spot, Wish};
use ecad_rules::Rules;
use ecad_shape::Places;
use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, Instant};

/// How many things are too close to each other, other than to filled areas.
fn too_close(board: &Board) -> Vec<String> {
    let close = [
        Kind::Clearance,
        Kind::ShortingItems,
        Kind::TracksCrossing,
        Kind::HoleClearance,
        Kind::CopperEdgeClearance,
        Kind::TrackWidth,
    ];
    let found = ecad_drc::check(board.clone(), true).findings;
    let is_fill = |f: &ecad_drc::Finding<Kind>| {
        f.items.iter().any(|i| i.name.contains("one") || i.name.contains("eardrop"))
    };
    let bad = found.iter().filter(|f| close.contains(&f.kind) && !is_fill(f));
    bad.map(|f| format!("{} at {:?}: {:?}", f.message, f.at, f.items)).collect()
}

/// Pads of two parts that belong to the same nets, by the parts and the layer. In each, the pads
/// of a net on both parts.
fn groups(board: &Board) -> Vec<(ecad_board::Layer, Vec<[(Place, Pt); 2]>)> {
    let mut out: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for n in 1..board.nets.len() as u32 {
        let net = NetId(n);
        let tracks: Vec<_> = board.tracks.iter().filter(|t| t.net == net).collect();
        let pads = board.footprints.iter().enumerate().flat_map(|(f, footprint)| {
            let pads = footprint.pads.iter().enumerate().filter(|(_, p)| p.net == net);
            pads.map(move |(i, p)| (f, Place::Pad(f as u32, i as u32), p))
        });
        let pads: Vec<_> = pads.collect();
        let [(f, from, a), (g, to, b)] = pads[..] else { continue };
        let Some(first) = tracks.first() else { continue };
        let on_layer = |l: LayerSet| l.contains(first.layer);
        let is_plain = tracks.iter().all(|t| t.layer == first.layer)
            && board.vias.iter().all(|v| v.net != net)
            && on_layer(a.layers)
            && on_layer(b.layers);
        if f != g && is_plain {
            let ends = [(from, a.position), (to, b.position)];
            out.entry((f, g, first.layer.name())).or_default().push((first.layer, ends));
        }
    }
    let groups = out.into_values().filter(|g| g.len() > 1);
    groups.map(|g| (g[0].0, g.into_iter().map(|t| t.1).collect())).collect()
}

/// Takes groups of tracks that lead from one part to another on one layer off real boards, and
/// lays them again side by side: moves the pointer there, and clicks on one of the pads.
/// `ROUTE_BOARDS` is a list of files, `ROUTE_CHECK` runs the design checks on each, and
/// `ROUTE_EMPTY` takes all other tracks and vias off too. `ROUTE_VIAS` lays them
/// over to the back with a row of vias halfway, and most of the way there.
#[test]
#[ignore = "needs boards"]
fn lays_groups_where_some_were() {
    const STEPS: usize = 20;
    let files = std::env::var("ROUTE_BOARDS").expect("ROUTE_BOARDS lists boards");
    let checks = std::env::var_os("ROUTE_CHECK").is_some();
    let around = std::env::var_os("ROUTE_AROUND").is_some();
    let empty = std::env::var_os("ROUTE_EMPTY").is_some();
    let with_vias = std::env::var_os("ROUTE_VIAS").is_some();
    let talks = std::env::var_os("ROUTE_TALK").is_some();
    let save = std::env::var("ROUTE_SAVE").ok();
    let only: Option<usize> = std::env::var("ROUTE_ONLY").ok().map(|n| n.parse().unwrap());
    let (mut all, mut begun, mut shown, mut ended) = (0, 0, 0, 0);
    let (mut lines, mut moves_there, mut worse) = (0, 0, 0);
    let mut moves: Vec<Duration> = Vec::new();
    for file in files.lines().filter(|l| !l.is_empty()) {
        let board = Board::open(std::path::Path::new(file)).unwrap();
        let mut here = [0; 3];
        for (number, (layer, group)) in groups(&board).into_iter().enumerate() {
            if only.is_some_and(|o| o != number) {
                continue;
            }
            let net_of = |p: Place| match p {
                Place::Pad(f, i) => board.footprints[f as usize].pads[i as usize].net,
                _ => NetId::NONE,
            };
            let nets: HashSet<NetId> = group.iter().map(|g| net_of(g[0].0)).collect();
            let tracks = board.tracks.iter().filter(|t| empty || nets.contains(&t.net));
            let vias = board.vias.iter().filter(|_| empty);
            let nodes: Vec<_> = tracks.map(|t| t.node).chain(vias.map(|v| v.node)).collect();
            let mut board = board.clone();
            board.edit("Remove", |e| e.delete(&nodes)).unwrap();
            let rules = Rules::load(&board, &Places::new(&board));
            let places = Places::with_rules(&board, &rules);
            let mode = if around { Mode::WalkAround } else { Mode::Shove };
            let settings = Settings { mode, ..Settings::default() };
            let mut router = Router::new(rules.on(&board, &places), settings);
            let pad = |router: &Router, (place, at): (Place, Pt)| {
                let shown = LayerSet::ALL_COPPER;
                let pointer = Pointer { at, reach: 0, grid: None, snaps: true, layer, shown };
                router.spot_on(place, &pointer).unwrap()
            };
            let middle = group[group.len() / 2];
            let starts = router.alike(pad(&router, middle[0]), layer);
            if starts.len() < 2 {
                continue;
            }
            (all, lines) = (all + 1, lines + starts.len());
            here[0] += 1;
            let names = |f: Place| match f {
                Place::Pad(f, _) => board.footprints[f as usize].reference().to_owned(),
                _ => String::new(),
            };
            let what = format!(
                "{number}: {} to {}, {} of {} lines",
                names(middle[0].0),
                names(middle[1].0),
                starts.len(),
                group.len()
            );
            if let Err(why) = router.start_several(&starts, layer, Wish::default()) {
                if talks {
                    println!("  {what}: {why:?}");
                }
                continue;
            }
            begun += 1;
            here[1] += 1;
            let end = pad(&router, middle[1]);
            let start = middle[0].1;
            let mut free = 0;
            let mut took = Duration::ZERO;
            for i in 1..=STEPS {
                let part = i as f64 / STEPS as f64;
                let at = start.vec() + (end.at - start).vec().scaled(part);
                let to = if i == STEPS { end } else { Spot::from(Vec2::round(at)) };
                let begin = Instant::now();
                router.go_to(to);
                let time = begin.elapsed();
                took = took.max(time);
                moves.push(time);
                free += usize::from(router.is_ok());
            }
            moves_there += free;
            shown += usize::from(free * 2 > STEPS);
            let is_there = if with_vias {
                // Halfway to the other side with a row of vias, and on from there.
                let on_way = |part: f64| {
                    Spot::from(Vec2::round(start.vec() + (end.at - start).vec().scaled(part)))
                };
                router.go_to(on_way(0.1));
                router.add_via(Layer::B_CU);
                router.go_to(on_way(0.5));
                let has_vias = router.is_ok();
                router.fix(on_way(0.5), false);
                has_vias && router.go_to(on_way(0.9)) | router.fix(on_way(0.9), true)
            } else {
                router.fix(end, false)
            };
            ended += usize::from(is_there);
            here[2] += usize::from(is_there);
            if talks {
                let ends = if is_there { "there" } else { "not there" };
                println!("  {what}: {ends}, {free} of {STEPS} moves, slowest {took:.0?}");
            }
            let Some(changes) = router.finish(false) else { continue };
            let mut after = board.clone();
            after.edit("Route", |e| changes.apply(e)).unwrap();
            if let Some(dir) = &save {
                let name = std::path::Path::new(file).file_stem().unwrap().to_string_lossy();
                for (when, board) in [("before", &board), ("after", &after)] {
                    let text = board.doc.write(Default::default());
                    std::fs::write(format!("{dir}/{name}-{number}-{when}.kicad_pcb"), text)
                        .unwrap();
                }
            }
            if checks {
                let (before, after) = (too_close(&board), too_close(&after));
                if after.len() > before.len() {
                    worse += 1;
                    println!("  {what}: {} places too close, then {}", before.len(), after.len());
                    for new in after.iter().filter(|a| !before.contains(a)).take(3) {
                        println!("    {new}");
                    }
                }
            }
            if with_vias {
                continue;
            }
            let is_new = |net| {
                changes.added.iter().any(|a| matches!(&a.copper, Copper::Track(t) if t.net == net))
            };
            assert!(starts.iter().all(|s| is_new(net_of(router.place(s.item.unwrap()).unwrap()))));
        }
        println!("{file}: {} groups, {} begun, {} ended", here[0], here[1], here[2]);
    }
    if moves.is_empty() {
        println!("no groups");
        return;
    }
    moves.sort_unstable();
    let part = |part: usize| moves[(moves.len() - 1) * part / 100];
    println!(
        "{all} groups with {lines} lines: {begun} begun, {shown} shown most of the way, {ended} ended"
    );
    println!("{moves_there} of {} moves show lines that fit; {worse} break rules", moves.len());
    println!(
        "one move: half {:.1?}, 90% {:.1?}, 99% {:.1?}, {:.1?}",
        part(50),
        part(90),
        part(99),
        part(100)
    );
}
