use ecad_board::{Board, NetId, ViaKind};
use ecad_rules::{NoShapes, Rules, Kind};
use std::collections::{HashMap, HashSet};
fn main() {
    println!("pads nets conns copper tracks vias blind len_mm zones classes custom size_mm path");
    for p in std::env::args().skip(1) {
        let Ok(b) = Board::open(p.as_ref()) else { continue };
        let mut pins: HashMap<NetId, usize> = HashMap::new();
        for pad in b.footprints.iter().flat_map(|f| &f.pads) { if pad.net != NetId::NONE { *pins.entry(pad.net).or_default() += 1; } }
        let conns: usize = pins.values().map(|c| c - 1).sum();
        let copper = b.layers.iter().filter(|l| l.layer.is_copper()).count();
        let len: f64 = b.tracks.iter().map(|t| t.start.distance(t.end)).sum::<f64>() / 1e6;
        if conns < 5 || b.tracks.len() < 10 { continue }
        let r = Rules::load(&b, &NoShapes);
        let classes: HashSet<_> = pins.keys().map(|n| r.net_class(*n).name.clone()).collect();
        let area = ecad_shape::closed::board_area(&b, 5000).area.bounds().size();
        let blind = b.vias.iter().filter(|v| v.kind != ViaKind::Through).count();
        let custom = r.has_custom(Kind::Clearance) as u8 + 2 * r.has_custom(Kind::TrackWidth) as u8 + 4 * r.has_custom(Kind::Disallow) as u8;
        println!("{:5} {:5} {:5} {:2} {:6} {:5} {:4} {:7.0} {:3} {:3} {} {:.0}x{:.0} {}", pins.values().sum::<usize>(), pins.len(), conns, copper, b.tracks.len(), b.vias.len(), blind, len, b.zones.len(), classes.len(), custom, area.0 as f64/1e6, area.1 as f64/1e6, p);
    }
}
