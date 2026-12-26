//! Measures what people do not like about tracks that a program made, on pairs of the same board:
//! `quality BOARD ROUTED [BOARD ROUTED ...]`. The first numbers are those of the finished board.

use ecad_advice::Advisor;
use ecad_board::{Board, NetId};
use ecad_geom::Pt;
use ecad_guide::Level;
use ecad_intent::Intent;
use ecad_roles::Roles;
use ecad_rules::Rules;
use ecad_shape::Places;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

#[derive(Default)]
struct Looks {
    length: f64,
    vias: usize,
    most_vias: usize,
    /// How much longer nets are than the straight lines between their pads.
    detours: Vec<(f64, String)>,
    bends: usize,
    sharp: usize,
    tiny: usize,
    odd: usize,
    /// Millimetres on layers that are planes.
    on_planes: f64,
    tips: BTreeMap<String, usize>,
    /// Millimetres of pairs, those of them side by side, and the differences in length.
    pairs: (f64, f64, Vec<(f64, String)>),
}

/// The length of the shortest tree of straight lines.
fn tree(points: &[Pt]) -> f64 {
    let mut far: Vec<f64> = points.iter().map(|p| p.distance(points[0])).collect();
    let mut left: Vec<usize> = (1..points.len()).collect();
    let mut sum = 0.0;
    while let Some(k) = (0..left.len()).min_by(|&a, &b| far[left[a]].total_cmp(&far[left[b]])) {
        let i = left.swap_remove(k);
        sum += far[i];
        left.iter().for_each(|&j| far[j] = far[j].min(points[i].distance(points[j])));
    }
    sum
}

fn look(path: &Path) -> Looks {
    let mut board = Board::open(path).unwrap();
    ecad_fill::refill(board.clone()).show(&mut board);
    let places = Places::new(&board);
    let rules = Rules::load(&board, &places);
    let task = ecad_autoroute::task::Task::new(&board, &rules, &places);
    let is_plane = |l| task.layers.iter().position(|&o| o == l).is_some_and(|l| l > 0 && l + 1 < task.layers.len() && task.prices[l] > 1.0);
    let mut out = Looks { vias: board.vias.len(), ..Default::default() };
    let mut pads: HashMap<NetId, Vec<Pt>> = HashMap::new();
    for p in board.footprints.iter().flat_map(|f| &f.pads) {
        pads.entry(p.net).or_default().push(p.position);
    }
    let mut length: HashMap<NetId, f64> = HashMap::new();
    let mut ends: HashMap<(Pt, ecad_board::Layer), Vec<(Pt, i32)>> = HashMap::new();
    for t in &board.tracks {
        let mm = t.start.distance(t.end) / 1e6;
        out.length += mm;
        out.on_planes += if is_plane(t.layer) { mm } else { 0.0 };
        *length.entry(t.net).or_default() += mm;
        out.tiny += (mm < 0.1) as usize;
        let (dx, dy) = ((t.end.x - t.start.x).abs(), (t.end.y - t.start.y).abs());
        out.odd += (t.mid.is_none() && dx > 1000 && dy > 1000 && (dx - dy).abs() > 1000) as usize;
        for (a, b) in [(t.start, t.end), (t.end, t.start)] {
            ends.entry((a, t.layer)).or_default().push((b, t.width));
        }
    }
    for ((at, _), others) in &ends {
        let [(a, _), (b, _)] = others[..] else { continue };
        let (u, v) = ((*at - a).vec(), (b - *at).vec());
        let cos = (u.x * v.x + u.y * v.y) / (u.length() * v.length()).max(1.0);
        out.bends += (cos < 0.995) as usize;
        out.sharp += (cos < -0.01) as usize;
    }
    if std::env::var("WHERE").is_ok() {
        let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
        for t in &board.tracks {
            let (dx, dy) = ((t.end.x - t.start.x).abs(), (t.end.y - t.start.y).abs());
            let is_odd = t.mid.is_none() && dx > 1000 && dy > 1000 && (dx - dy).abs() > 1000;
            let long = t.start.distance(t.end);
            if !is_odd && long >= 1e5 {
                continue;
            }
            let mut ways = [t.start, t.end].map(|p| {
                let on_pad = board.footprints.iter().flat_map(|f| &f.pads).any(|d| d.net == t.net && d.position.distance(p) < 0.4e6);
                let on_via = board.vias.iter().any(|v| v.position.distance(p) < 1e3);
                let others = ends.get(&(p, t.layer)).map_or(0, |e| e.len());
                if on_via { "via" } else if on_pad { "pad" } else if others > 2 { "joint" } else if others == 2 { "corner" } else { "end" }
            });
            ways.sort_unstable();
            let far = if long < 2e4 { "<20um" } else if long < 1e5 { "<0.1mm" } else { "long" };
            *kinds.entry(format!("{}-{} {} {far}", ways[0], ways[1], if is_odd { "odd" } else { "straight" })).or_default() += 1;
        }
        println!("{} {kinds:#?}", path.display());
    }
    let mut vias: HashMap<NetId, usize> = HashMap::new();
    board.vias.iter().for_each(|v| *vias.entry(v.net).or_default() += 1);
    let planes: Vec<NetId> = board.zones.iter().map(|z| z.net).collect();
    for (net, points) in &pads {
        if *net == NetId::NONE || planes.contains(net) || points.len() < 2 {
            continue;
        }
        out.most_vias = out.most_vias.max(vias.get(net).copied().unwrap_or(0));
        let straight = tree(points) / 1e6;
        if let Some(&own) = length.get(net).filter(|_| straight > 2.0) {
            out.detours.push((own / straight, board.nets[net.0 as usize].clone()));
        }
    }
    out.detours.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.pairs = pairs(&board, &rules);
    let advisor = Advisor::new(&board, &rules);
    for t in advisor.tracks(&board).iter().filter(|t| t.level != Level::Good) {
        *out.tips.entry(t.key.to_string()).or_default() += 1;
        if std::env::var("TELL").is_ok_and(|k| k == t.key) {
            println!("{}: {}\n    {}", path.display(), t.title, t.says);
        }
    }
    out
}

/// How well the two lines of pairs stay together.
fn pairs(board: &Board, rules: &Rules) -> (f64, f64, Vec<(f64, String)>) {
    let intent = Intent::of(board, &Roles::of(board), rules);
    let mut out = (0.0, 0.0, Vec::new());
    for (p, n) in intent.pairs() {
        let of = |net: NetId| board.tracks.iter().filter(move |t| t.net == net);
        let long = |net: NetId| of(net).map(|t| t.start.distance(t.end)).sum::<f64>() / 1e6;
        if long(p).min(long(n)) < 1.0 {
            continue;
        }
        out.0 += long(p);
        let before = out.1;
        for t in of(p) {
            let count = (t.start.distance(t.end) / 50_000.0).ceil().max(1.0);
            for i in 0..count as usize {
                let at = t.start.vec() + (t.end - t.start).vec().scaled((i as f64 + 0.5) / count);
                let is_near = of(n).filter(|o| o.layer == t.layer).any(|o| {
                    let far = ecad_autoroute::solid::point_to_side(at, o.start.vec(), o.end.vec());
                    far - (t.width + o.width) as f64 / 2.0 < 300_000.0
                });
                out.1 += if is_near { t.start.distance(t.end) / 1e6 / count } else { 0.0 };
            }
        }
        if std::env::var("PAIRS").is_ok() {
            println!("    {:40} {:7.2} {:7.2} mm, {:3.0} % side by side", board.nets[p.0 as usize], long(p), long(n), 100.0 * (out.1 - before) / long(p));
        }
        out.2.push(((long(p) - long(n)).abs(), board.nets[p.0 as usize].clone()));
    }
    out.2.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

fn main() {
    let files: Vec<String> = std::env::args().skip(1).collect();
    let mut all: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    println!("{:22} {:>13} {:>11} {:>9} {:>11} {:>11} {:>13} {:>11} {:>9} {:>9} {:>9}", "board", "mm", "vias", "most", "detour", "95 of 100", "worst", "bends", "sharp", "tiny", "odd");
    for pair in files.as_chunks::<2>().0 {
        let [a, b] = [look(pair[0].as_ref()), look(pair[1].as_ref())];
        let name = Path::new(&pair[0]).file_stem().unwrap().to_string_lossy().into_owned();
        let part = |l: &Looks, share: f64| l.detours.get(((l.detours.len() as f64 * share) as usize).min(l.detours.len().saturating_sub(1))).map_or(0.0, |d| d.0);
        let two = |f: &dyn Fn(&Looks) -> String| format!("{}/{}", f(&a), f(&b));
        println!(
            "{name:22.22} {:>13} {:>11} {:>9} {:>11} {:>11} {:>13} {:>11} {:>9} {:>9} {:>9}",
            two(&|l| format!("{:.0}", l.length)),
            two(&|l| l.vias.to_string()),
            two(&|l| l.most_vias.to_string()),
            two(&|l| format!("{:.2}", part(l, 0.5))),
            two(&|l| format!("{:.2}", part(l, 0.95))),
            two(&|l| format!("{:.2}", part(l, 1.0))),
            two(&|l| l.bends.to_string()),
            two(&|l| l.sharp.to_string()),
            two(&|l| l.tiny.to_string()),
            two(&|l| l.odd.to_string()),
        );
        if !a.pairs.2.is_empty() || !b.pairs.2.is_empty() {
            let share = |l: &Looks| format!("{:.0}%", 100.0 * l.pairs.1 / l.pairs.0.max(0.001));
            let skew = |l: &Looks, k: f64| l.pairs.2.get(((l.pairs.2.len() as f64 * k) as usize).min(l.pairs.2.len().max(1) - 1)).map_or(String::new(), |s| format!("{:.2}", s.0));
            println!(
                "    {} pairs: side by side {}, difference in length {} mm, 90 of 100 {}, worst {} (ours: {})",
                b.pairs.2.len(), two(&share), two(&|l| skew(l, 0.5)), two(&|l| skew(l, 0.9)), two(&|l| skew(l, 1.0)), b.pairs.2.last().map_or("", |s| &s.1),
            );
        }
        if a.on_planes + b.on_planes > 0.0 {
            println!("    on planes: {} mm", two(&|l| format!("{:.0}", l.on_planes)));
        }
        if let Some(w) = b.detours.last() {
            println!("    our worst: {} with {:.2}", w.1, w.0);
        }
        let mut keys: Vec<&String> = a.tips.keys().chain(b.tips.keys()).collect();
        keys.sort_unstable();
        keys.dedup();
        for k in keys {
            let (x, y) = (a.tips.get(k).copied().unwrap_or(0), b.tips.get(k).copied().unwrap_or(0));
            println!("    {k}: {x}/{y}");
            let sum = all.entry(k.clone()).or_default();
            *sum = (sum.0 + x, sum.1 + y);
        }
    }
    println!("all boards");
    all.iter().for_each(|(k, (x, y))| println!("    {k}: {x}/{y}"));
}
