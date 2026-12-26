//! Takes the tracks off finished boards, routes them again, and lets KiCad compare both.

use ecad_autoroute::wishes::{VARIABLES, Wishes};
use ecad_autoroute::{Outcome, real::gaps, route_task, stitch::add_ground_vias, strip, task::Task};
use ecad_board::Board;
use ecad_compute::Watch;
use ecad_rules::Rules;
use ecad_shape::Places;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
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
fn count_gaps(board: &Board, rules: &Rules, log: bool) -> usize {
    let gaps = gaps(board, rules);
    for g in gaps.iter().take(if log { 10 } else { 0 }) {
        eprintln!("gap: {g:?}");
    }
    gaps.len()
}

const WRONG: &str = "with tracks or vias";
/// What a router can be blamed for, if a track or via is in it.
const OURS: &[&str] = &[
    "clearance", "creepage", "tracks_crossing", "shorting_items", "hole_clearance", "copper_edge_clearance", "track_width",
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
        let tracks = strip(&mut board).unwrap();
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
        // Wishes come from the environment, by the names that projects have for them.
        let wishes = VARIABLES.map(|v| std::env::var(v).unwrap_or_default());
        let (mut wishes, wrong) = Wishes::read(&wishes.each_ref().map(|w| &w[..]));
        // What the old tracks tell, as when a person routes a board again.
        if std::env::var("BEFORE").is_ok_and(|b| b == "1") {
            wishes.before = tracks;
        }
        let (mut plans, notes) = wishes.plans(&board, &rules);
        wrong.iter().chain(&notes).for_each(|n| eprintln!("{n}"));
        let plan = Arc::new(plans.pop().unwrap());
        let mut task = Task::planned(&board, &rules, &places, plan.clone());
        if std::env::var("PAIRS").is_ok_and(|p| p == "0") {
            task.pairs.clear();
        }
        let conns: usize = task.nets.iter().skip(1).map(|n| n.pins.len().saturating_sub(1)).sum();
        let log = std::env::var("LOG").is_ok();
        let layers = task.layers.len();
        if log {
            for c in &task.classes {
                eprintln!("{c:?}");
            }
        }
        let mut found = route_task(task, &board, &rules, &watch, log);
        add_ground_vias(&board, &rules, &plan, &watch, &mut found);
        let Outcome { copper: new, open: left, ground_vias, .. } = found;
        if log {
            for o in left.iter().take(10) {
                eprintln!("open: {} from {} {} to {} {}{}", board.nets[o.net.0 as usize], o.from.x as f64 / 1e6, o.from.y as f64 / 1e6, o.to.x as f64 / 1e6, o.to.y as f64 / 1e6, if o.is_impossible() { ", impossible" } else { "" });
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
            if log {
                eprintln!("ours {ours:?}\ntheirs {theirs:?}");
            }
        }
        if !with_drc {
            open = count_gaps(&routed, &rules, log).to_string();
        }
        if log && open.split('/').next() != Some(&missing.to_string()) {
            eprintln!("the router thinks that {missing} are open");
        }
        eprintln!("{ground_vias} vias join areas, {} stand in pads", new.vias.iter().filter(|v| v.in_pad.is_some()).count());
        println!("{name:28} {conns:5} {:6} {open:>12} {:>13} {:>11} {wrong:>11} {seconds:7.1}", layers, format!("{:.0}/{:.0}", new.length(), human.0), format!("{}/{}", new.vias.len(), human.1));
    }
}
