//! Real boards, with some of their tracks laid once more.

use ecad_board::{Board, LayerSet, NetId};
use ecad_route::{Place, Pointer, Router, Settings, Wish};
use ecad_rules::Rules;
use ecad_shape::Places;

/// Takes the tracks between two pads off real boards and leads new ones there. It was possible
/// before, so it should be again. `ROUTE_BOARDS` is a list of files.
#[test]
#[ignore = "needs boards"]
fn leads_tracks_where_some_were() {
    let files = std::env::var("ROUTE_BOARDS").expect("ROUTE_BOARDS lists boards");
    let (mut all, mut plain, mut led) = (0, 0, 0);
    let mut slowest = std::time::Duration::ZERO;
    let mut time = std::time::Duration::ZERO;
    for file in files.lines().filter(|l| !l.is_empty()) {
        let board = Board::open(std::path::Path::new(file)).unwrap();
        let (mut count, mut by_itself, mut with_help) = (0, 0, 0);
        for n in 1..board.nets.len() as u32 {
            let net = NetId(n);
            let tracks: Vec<_> = board.tracks.iter().filter(|t| t.net == net).collect();
            let pads = board.footprints.iter().enumerate().flat_map(|(f, footprint)| {
                let pads = footprint.pads.iter().enumerate().filter(|(_, p)| p.net == net);
                pads.map(move |(i, p)| (Place::Pad(f as u32, i as u32), p))
            });
            let pads: Vec<_> = pads.collect();
            let [(from, a), (to, b)] = pads[..] else { continue };
            let Some(first) = tracks.first() else { continue };
            let is_on = |l: LayerSet| l.contains(first.layer);
            if tracks.iter().any(|t| t.layer != first.layer || t.width != first.width)
                || board.vias.iter().any(|v| v.net == net)
                || !is_on(a.layers)
                || !is_on(b.layers)
            {
                continue;
            }
            let (layer, width) = (first.layer, first.width);
            let nodes: Vec<_> = tracks.iter().map(|t| t.node).collect();
            let mut board = board.clone();
            board.edit("Remove", |e| e.delete(&nodes)).unwrap();
            let rules = Rules::load(&board, &Places::new(&board));
            let places = Places::with_rules(&board, &rules);
            let mut router = Router::new(rules.on(&board, &places), Settings::default());
            let pad = |router: &Router, place: Place, at| {
                let shown = LayerSet::ALL_COPPER;
                let pointer = Pointer { at, reach: 0, grid: None, snaps: true, layer, shown };
                router.spot_on(place, &pointer).unwrap()
            };
            let wish = Wish { width: Some(width), ..Wish::default() };
            let start = pad(&router, from, a.position);
            if router.start_route(start, layer, wish).is_err() {
                continue;
            }
            let end = pad(&router, to, b.position);
            count += 1;
            router.go_to(end);
            by_itself += usize::from(router.ends().is_some_and(|e| e.1 == end.at));
            let start = std::time::Instant::now();
            let is_there = router.lead_to(end, true);
            let took = start.elapsed();
            (time, slowest) = (time + took, slowest.max(took));
            with_help += usize::from(is_there);
            if !is_there {
                let (name, got) = (&board.nets[n as usize], router.ends().unwrap().1);
                println!("  {name} on {}: got to {got:?}, {took:.0?}", layer.name());
            }
        }
        println!("{file}: {by_itself} without help, {with_help} with help of {count}");
        (all, plain, led) = (all + count, plain + by_itself, led + with_help);
    }
    println!(
        "{plain} without help, {led} with help of {all}; {:?} each, slowest {slowest:?}",
        time / all.max(1) as u32
    );
}
