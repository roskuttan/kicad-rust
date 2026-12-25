//! Takes the tracks off finished boards, routes them again, and lets KiCad compare both.

use ecad_autoroute::{Outcome, outcome, route::Router, strip, task::Task};
use ecad_board::Board;
use ecad_compute::Watch;
use ecad_connect::Network;
use ecad_rules::Rules;
use ecad_shape::{Places, item::Outlines};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

/// What KiCad finds wrong on a board, by kind. Tracks that were there before are not to blame.
fn check(board: &Path, before: &HashSet<String>, is_known: bool) -> Option<BTreeMap<String, usize>> {
    let report = board.with_extension("json");
    if !(is_known && report.exists()) {
        let cli = std::env::var("KICAD_CLI").unwrap_or("kicad-cli".into());
        let mut cmd = Command::new(cli);
        cmd.args(["pcb", "drc", "--format", "json", "--severity-all", "--refill-zones", "-o"]).arg(&report).arg(board);
        cmd.output().ok()?;
    }
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&report).ok()?).ok()?;
    let mut found = BTreeMap::new();
    for list in ["violations", "unconnected_items"] {
        for v in json[list].as_array()? {
            if v["severity"] == "error" || list == "unconnected_items" {
                let kind = v["type"].as_str()?;
                *found.entry(kind.to_owned()).or_default() += 1;
                let is_track = |i: &serde_json::Value| i["description"].as_str().is_some_and(|d| d.starts_with("Track") || d.contains("Via "));
                let of_tracks = |i: &serde_json::Value| is_track(i) && i["uuid"].as_str().is_none_or(|u| !before.contains(u));
                if OURS.contains(&kind) && v["items"].as_array()?.iter().any(of_tracks) {
                    *found.entry(WRONG.to_owned()).or_default() += 1;
                }
            }
        }
    }
    Some(found)
}

/// The connections that are missing once the zones are poured, counted as KiCad does.
fn gaps(board: &Board, log: bool) -> usize {
    let mut board = board.clone();
    let poured = ecad_fill::refill(board.clone());
    poured.show(&mut board);
    ecad_connect::settle_nets(&mut board);
    let outlines = Outlines::without_rules(&board, 5_000);
    let gaps = Network::new(&outlines).gaps();
    for g in gaps.iter().take(if log { 10 } else { 0 }) {
        eprintln!("gap: {g:?}");
    }
    gaps.len()
}

const WRONG: &str = "with tracks or vias";
/// What a router can be blamed for, if a track or via is in it.
const OURS: &[&str] = &[
    "clearance", "tracks_crossing", "shorting_items", "hole_clearance", "copper_edge_clearance", "track_width",
    "via_diameter", "annular_width", "drill_out_of_range", "hole_to_hole", "items_not_allowed", "zones_intersect", "holes_co_located",
];

fn main() {
    let out: PathBuf = std::env::var("OUT").unwrap_or("/tmp/routed".into()).into();
    let with_drc = std::env::var("DRC").is_ok_and(|v| v == "1");
    let _ = std::fs::create_dir_all(&out);
    println!("{:28} {:>5} {:>6} {:>12} {:>13} {:>11} {:>11} {:>7}", "board", "conns", "layers", "open", "length mm", "vias", "violations", "s");
    for path in std::env::args().skip(1).map(PathBuf::from) {
        let mut board = match Board::open(&path) {
            Ok(b) => b,
            Err(e) => {
                println!("{}: {e}", path.display());
                continue;
            }
        };
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let sum = |board: &Board| (board.tracks.iter().map(|t| t.start.distance(t.end)).sum::<f64>() / 1e6, board.vias.len());
        let all = sum(&board);
        strip(&mut board).unwrap();
        let kept = sum(&board);
        let human = (all.0 - kept.0, all.1 - kept.1);
        let nodes = board.tracks.iter().map(|t| t.node).chain(board.vias.iter().map(|v| v.node));
        let before: HashSet<String> = nodes.filter_map(|n| Some(board.doc.text(board.doc.arg(board.doc.find(n, "uuid")?, 0)?).into_owned())).collect();
        let watch = std::sync::Arc::new(Watch::default());
        if let Some(s) = std::env::var("STOP").ok().and_then(|s| s.parse().ok()) {
            let watch = watch.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs_f64(s));
                watch.stop();
            });
        }
        let start = Instant::now();
        let places = Places::new(&board);
        let rules = Rules::load(&board, &places);
        let task = Task::new(&board, &rules, &places);
        let step = std::env::var("STEP").ok().and_then(|s| s.parse().ok()).map_or(task.grid_step(), |mm: f64| mm * 1e6);
        let conns: usize = task.nets.iter().skip(1).map(|n| n.pins.len().saturating_sub(1)).sum();
        let mut router = Router::new(&task, step, &watch);
        router.log = std::env::var("LOG").is_ok();
        if router.log {
            for c in &task.classes {
                eprintln!("{c:?}");
            }
            let g = &router.maps.grid;
            eprintln!("{} maps of tracks, {} of vias, {}x{}x{}; set up in {:?}", router.maps.tracks.len(), router.maps.vias.len(), g.columns, g.rows, g.layers, start.elapsed());
        }
        router.run();
        if router.log {
            eprintln!("routed in {:?}", start.elapsed());
        }
        let routed_in = start.elapsed();
        let Outcome { copper: new, open: left, .. } = outcome(&mut router);
        if router.log {
            eprintln!("step {:.4} mm, tidied in {:?}: {:.0} mm, {} pieces", step / 1e6, start.elapsed() - routed_in, new.length(), new.tracks.len());
            for o in left.iter().take(10) {
                eprintln!("open: {} from {} {} to {} {}{}", board.nets[o.net.0 as usize], o.from.x as f64 / 1e6, o.from.y as f64 / 1e6, o.to.x as f64 / 1e6, o.to.y as f64 / 1e6, if o.is_impossible { ", impossible" } else { "" });
            }
        }
        let missing = left.len();
        let seconds = start.elapsed().as_secs_f64();
        let folder = out.join(&name);
        let _ = std::fs::create_dir_all(&folder);
        let mut routed = board.clone();
        new.add_to(&mut routed).unwrap();
        let file = folder.join(path.file_name().unwrap());
        std::fs::write(&file, routed.doc.write(Default::default())).unwrap();
        for ext in ["kicad_pro", "kicad_dru"] {
            let _ = std::fs::copy(path.with_extension(ext), file.with_extension(ext));
        }
        let (mut open, mut wrong) = (String::new(), String::new());
        if with_drc {
            let original = folder.join("human.kicad_pcb");
            // The check of the finished board is needed only once.
            std::fs::copy(&path, &original).unwrap();
            for ext in ["kicad_pro", "kicad_dru"] {
                let _ = std::fs::copy(path.with_extension(ext), original.with_extension(ext));
            }
            let (ours, theirs) = rayon::join(|| check(&file, &before, false), || check(&original, &HashSet::new(), true));
            let (ours, theirs) = (ours.unwrap_or_default(), theirs.unwrap_or_default());
            let open_in = |m: &BTreeMap<String, usize>| m.get("unconnected_items").copied().unwrap_or(0);
            let wrong_in = |m: &BTreeMap<String, usize>| m.get(WRONG).copied().unwrap_or(0);
            open = format!("{}/{}", open_in(&ours), open_in(&theirs));
            wrong = format!("{}/{}", wrong_in(&ours), wrong_in(&theirs));
            if router.log {
                eprintln!("ours {ours:?}\ntheirs {theirs:?}");
            }
        }
        if !with_drc {
            open = gaps(&routed, router.log).to_string();
        }
        if router.log && open.split('/').next() != Some(&missing.to_string()) {
            eprintln!("the router thinks that {missing} are open");
        }
        println!("{name:28} {conns:5} {:6} {open:>12} {:>13} {:>11} {wrong:>11} {seconds:7.1}", task.layers.len(), format!("{:.0}/{:.0}", new.length(), human.0), format!("{}/{}", new.vias.len(), human.1));
    }
}
