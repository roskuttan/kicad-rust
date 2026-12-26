//! Leads the pads of chips out, on made up boards and on real ones.

use ecad_board::Board;
use ecad_drc::Kind;
use ecad_route::{Escape, Escaped, Fate, Place, Router, Settings};
use ecad_rules::Rules;
use ecad_shape::Places;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::time::{Duration, Instant};

const CLOSE: [Kind; 6] = [
    Kind::Clearance,
    Kind::ShortingItems,
    Kind::TracksCrossing,
    Kind::HoleClearance,
    Kind::HoleToHole,
    Kind::CopperEdgeClearance,
];

/// What is too close on a board, without its areas.
fn faults(board: &Board) -> Vec<String> {
    let mut board = board.clone();
    board.zones.retain(|z| z.keepout.is_some());
    let found = ecad_drc::check(board, true).findings;
    let found = found.iter().filter(|f| CLOSE.contains(&f.kind));
    let tell = |f: &ecad_drc::Finding<Kind>| {
        let items: Vec<&str> = f.items.iter().map(|i| &*i.name).collect();
        let (x, y) = (f64::from(f.at.x) / 1e6, f64::from(f.at.y) / 1e6);
        format!("{} {} at {x:.3},{y:.3}", f.message, items.join(" / "))
    };
    found.map(tell).collect()
}

fn escape(board: &mut Board, part: &str, wish: &Escape) -> Escaped {
    let f = board.footprints.iter().position(|f| f.reference() == part).expect("the part");
    let pads: Vec<Place> = (0..board.footprints[f].pads.len() as u32).map(|i| Place::Pad(f as u32, i)).collect();
    let rules = Rules::load(board, &Places::new(board));
    let out = {
        let places = Places::with_rules(board, &rules);
        let mut router = Router::new(rules.on(board, &places), Settings::default());
        router.escape(&pads, wish, Duration::from_secs(20))
    };
    board.edit("Fan out", |e| out.changes.apply(e)).unwrap();
    out
}

/// How neat it is: pairs with both lines on one layer beside each other, of how many, and how many
/// tracks on the same layer have to cross each other on their way on.
fn neatness(board: &Board, out: &Escaped) -> String {
    let pad = |p: Place| match p {
        Place::Pad(f, i) => &board.footprints[f as usize].pads[i as usize],
        _ => unreachable!(),
    };
    let part = match out.pads[0].0 {
        Place::Pad(f, _) => f as usize,
        _ => unreachable!(),
    };
    let mut exits = Vec::new();
    for (place, fate) in &out.pads {
        let Fate::Out(layer, at) = fate else { continue };
        let net = pad(*place).net;
        let others = board.footprints.iter().enumerate().filter(|(f, _)| *f != part);
        let there = others.flat_map(|(_, f)| &f.pads).filter(|p| p.net == net).map(|p| p.position);
        let target = there.min_by_key(|p| p.distance_sq(pad(*place).position));
        exits.push((net, *layer, *at, target.unwrap_or(*at)));
    }
    let (mut pairs, mut near) = (0, 0);
    let mut crossings = 0;
    let side = |a: ecad_geom::Pt, b: ecad_geom::Pt, p: ecad_geom::Pt| (b - a).vec().cross((p - a).vec()) > 0.0;
    for (i, a) in exits.iter().enumerate() {
        for b in &exits[i + 1..] {
            let name = |n: ecad_board::NetId| &board.nets[n.0 as usize];
            if ecad_rules::pair_name(name(a.0)).is_some_and(|(_, other, _)| other == *name(b.0)) {
                pairs += 1;
                near += usize::from(a.1 == b.1 && a.2.distance(b.2) < f64::from(out.pitch) * 1.05);
            }
            let is_crossing = side(a.2, a.3, b.2) != side(a.2, a.3, b.3) && side(b.2, b.3, a.2) != side(b.2, b.3, a.3);
            crossings += usize::from(a.1 == b.1 && is_crossing);
        }
    }
    format!("pairs together {near} of {pairs}, {crossings} crossings among {}", exits.len())
}

fn tell(out: &Escaped) -> String {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for (_, fate) in &out.pads {
        let name = match fate {
            Fate::Out(l, _) => format!("out {l:?}"),
            Fate::Down(_) => "down".into(),
            other => format!("{other:?}"),
        };
        *counts.entry(name).or_default() += 1;
    }
    let mm = |v: i32| f64::from(v) / 1e6;
    format!(
        "pitch {} widths {} {} via {}/{} vias {} layers {:?}: {counts:?}",
        mm(out.pitch), mm(out.widths[0]), mm(out.widths[1]), mm(out.via.0), mm(out.via.1), out.vias, out.layers
    )
}

/// `ROUTE_BOARDS` is a list of files, `ROUTE_PARTS` names the parts, `ROUTE_BARE` takes all tracks
/// and vias off first, and `ROUTE_SAVE=dir` saves the boards.
#[test]
#[ignore = "needs boards"]
fn chips_of_real_boards() {
    let files = std::env::var("ROUTE_BOARDS").expect("ROUTE_BOARDS lists boards");
    let parts = std::env::var("ROUTE_PARTS").expect("ROUTE_PARTS lists parts");
    for file in files.lines().filter(|l| !l.is_empty()) {
        let mut board = Board::open(std::path::Path::new(file)).unwrap();
        if std::env::var_os("ROUTE_BARE").is_some() {
            let all: Vec<_> = board.tracks.iter().map(|t| t.node).chain(board.vias.iter().map(|v| v.node)).collect();
            board.edit("Strip", |e| e.delete(&all)).unwrap();
        }
        let save = |board: &Board, what: &str| {
            let Ok(dir) = std::env::var("ROUTE_SAVE") else { return };
            let name = std::path::Path::new(file).file_stem().unwrap().to_string_lossy();
            let file = std::path::Path::new(&dir).join(format!("{name}-{what}.kicad_pcb"));
            std::fs::write(file, board.doc.write(Default::default())).unwrap();
        };
        save(&board, "before");
        let before = faults(&board);
        for part in parts.split_whitespace() {
            let start = Instant::now();
            let out = escape(&mut board, part, &Escape::default());
            println!("{part} in {:?}: {}\n  {}", start.elapsed(), tell(&out), neatness(&board, &out));
            for (place, why) in out.open() {
                let Place::Pad(f, p) = place else { continue };
                let pad = &board.footprints[f as usize].pads[p as usize];
                println!("  open {} {} {why:?}", pad.number, board.nets[pad.net.0 as usize]);
            }
        }
        let new: Vec<String> = faults(&board).into_iter().filter(|f| !before.contains(f)).collect();
        println!("{} too close", new.len());
        new.iter().take(8).for_each(|f| println!("  {f}"));
        save(&board, "after");
    }
}

/// A chip with so many balls in a row, and around it a pad for each of its signals. Every third
/// ball in the middle is a supply that has a layer of its own.
fn made_up(count: usize, pitch: f64, ball: f64, layers: usize, turn: f64) -> Board {
    let mut nets = vec![String::new(), "GND".to_owned()];
    let (mut balls, mut pads) = (String::new(), String::new());
    let half = (count as f64 - 1.0) / 2.0;
    let mut around: Vec<(f64, usize)> = Vec::new();
    for y in 0..count {
        for x in 0..count {
            let (px, py) = ((x as f64 - half) * pitch, (y as f64 - half) * pitch);
            let is_deep = [x, y].iter().all(|&v| v >= 2 && v + 2 < count);
            let net = if is_deep && (x + 2 * y) % 3 == 0 {
                1
            } else {
                nets.push(format!("S{x}_{y}"));
                around.push((py.atan2(px), nets.len() - 1));
                nets.len() - 1
            };
            let _ = writeln!(
                balls,
                r#"(pad "{}{}" smd circle (at {px} {py} {turn}) (size {ball} {ball}) (layers "F.Cu" "F.Mask") (net {net} "{}"))"#,
                (b'A' + y as u8) as char, x + 1, nets[net]
            );
        }
    }
    around.sort_by(|a, b| a.0.total_cmp(&b.0));
    let radius = (count as f64 * pitch).max(around.len() as f64 * 0.9 / 6.0) + 4.0;
    let total = around.len() as f64;
    for (i, (_, net)) in around.iter().enumerate() {
        let a = -std::f64::consts::PI + (i as f64 + 0.5) / total * 2.0 * std::f64::consts::PI;
        let _ = writeln!(
            pads,
            r#"(pad "{}" thru_hole circle (at {:.4} {:.4}) (size 0.6 0.6) (drill 0.3) (layers "*.Cu" "*.Mask") (net {net} "{}"))"#,
            i + 1, a.cos() * radius, a.sin() * radius, nets[*net]
        );
    }
    let inner: String = (1..layers - 1).map(|i| format!("({} \"In{i}.Cu\" signal)", 2 * i + 2)).collect();
    let list: String = nets.iter().enumerate().map(|(i, n)| format!("(net {i} \"{n}\")\n")).collect();
    let r = radius + 2.0;
    let text = format!(
        r#"(kicad_pcb (version 20241229) (generator "test") (general (thickness 1.6)) (paper "A3")
        (layers (0 "F.Cu" signal) {inner} (2 "B.Cu" signal) (5 "F.SilkS" user) (1 "F.Mask" user) (3 "B.Mask" user) (25 "Edge.Cuts" user) (31 "F.CrtYd" user))
        (setup (pad_to_mask_clearance 0)) {list}
        (footprint "t:BGA" (layer "F.Cu") (at 100 100 {turn}) (property "Reference" "U1" (at 0 0) (layer "F.SilkS") (hide yes)) (attr smd) {balls})
        (footprint "t:Ring" (layer "F.Cu") (at 100 100) (property "Reference" "J1" (at 0 0) (layer "F.SilkS") (hide yes)) {pads})
        (gr_rect (start {0} {0}) (end {1} {1}) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))
        (zone (net 1) (net_name "GND") (layer "In1.Cu") (hatch edge 0.5) (connect_pads (clearance 0.1)) (min_thickness 0.1)
          (fill yes (thermal_gap 0.2) (thermal_bridge_width 0.2)) (polygon (pts (xy {2} {2}) (xy {3} {2}) (xy {3} {3}) (xy {2} {3})))))"#,
        100.0 - r, 100.0 + r, 100.0 - r + 0.6, 100.0 + r - 0.6
    );
    let dir = std::env::temp_dir().join(format!("ecad-escape-{}-{count}-{layers}-{turn}-{pitch}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let project = r#"{"board":{"design_settings":{"rules":{"min_clearance":0.1,"min_track_width":0.1,"min_via_diameter":0.4,"min_through_hole_diameter":0.2,"min_hole_clearance":0.15,"min_hole_to_hole":0.2,"min_via_annular_width":0.1,"min_copper_edge_clearance":0.3}}},
        "net_settings":{"classes":[{"name":"Default","clearance":0.1,"track_width":0.1,"via_diameter":0.5,"via_drill":0.25}]}}"#;
    std::fs::write(dir.join("t.kicad_pro"), project).unwrap();
    let file = dir.join("t.kicad_pcb");
    std::fs::write(&file, text).unwrap();
    Board::open(&file).unwrap()
}

#[test]
fn made_up_chips_get_out() {
    let cases = [(6, 0.8, 0.4, 4, 0.0), (10, 0.8, 0.4, 4, 0.0), (10, 1.0, 0.5, 4, 90.0), (16, 0.8, 0.4, 6, 0.0), (10, 0.8, 0.4, 4, 45.0), (10, 0.8, 0.4, 4, 30.0), (20, 1.0, 0.45, 8, 0.0), (12, 0.65, 0.3, 6, 0.0), (10, 0.5, 0.25, 4, 0.0)];
    for (count, pitch, ball, layers, turn) in cases {
        let mut board = made_up(count, pitch, ball, layers, turn);
        if pitch == 0.5 {
            let out = escape(&mut board.clone(), "U1", &Escape { vias_in_pads: true, ..Escape::default() });
            println!("in pads: {}", tell(&out));
        }
        let before = faults(&board);
        let start = Instant::now();
        let out = escape(&mut board, "U1", &Escape::default());
        println!("{count}x{count} at {pitch}, {layers} layers, {turn}° in {:?}: {}", start.elapsed(), tell(&out));
        println!("  {}", neatness(&board, &out));
        let new: Vec<String> = faults(&board).into_iter().filter(|f| !before.contains(f)).collect();
        new.iter().take(5).for_each(|f| println!("  {f}"));
        if let Ok(dir) = std::env::var("ROUTE_SAVE") {
            let name = format!("{count}-{pitch}-{turn}.kicad_pcb");
            std::fs::write(std::path::Path::new(&dir).join(name), board.doc.write(Default::default())).unwrap();
        }
    }
}
