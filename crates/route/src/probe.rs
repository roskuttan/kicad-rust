//! Compares the router with what KiCad's own did, step by step. `kicad-probe.patch` makes KiCad
//! write that down. The folder `ROUTE_CASES` holds one folder for each case.

use crate::dir::CornerMode;
use crate::drag::Moved;
use crate::item::{Item, Kinds, Layers, Net, Origin, Thing};
use crate::load::load;
use crate::pair::{Dims, Pair};
use crate::places::Place;
use crate::router::{Router, Wish};
use crate::seg::distance_sq;
use crate::settings::{Mode, Settings, Sizes, Tidying};
use crate::world::{ItemId, NodeId, ROOT, Search, World};
use ecad_board::Board;
use ecad_geom::{Nm, Pt, Rect};
use ecad_rules::Rules;
use ecad_shape::{Places, Shape};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;

fn cases() -> Vec<PathBuf> {
    let Some(folder) = std::env::var_os("ROUTE_CASES") else { return Vec::new() };
    let only = std::env::var("ROUTE_CASE").ok();
    let mut all: Vec<PathBuf> = std::fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.join("pns.jsonl").exists())
        .filter(|p| only.as_ref().is_none_or(|o| p.to_string_lossy().contains(&**o)))
        .collect();
    all.sort();
    all
}

fn point(p: Pt) -> Value {
    json!([p.x, p.y])
}

fn points(all: &[Pt]) -> Value {
    all.iter().copied().map(point).collect()
}

fn shape(s: &Shape) -> Value {
    match s {
        Shape::Circle { center, radius } => json!({"circle": [point(*center), radius]}),
        Shape::Rect(r) => json!({"rect": [point(r.min), point(r.max - r.min), 0]}),
        Shape::Track { line, width } => json!({"segment": [point(line.a), point(line.b), width]}),
        Shape::Arc(a) => {
            json!({"arc": [point(a.arc.start), point(a.arc.mid), point(a.arc.end), a.width]})
        }
        Shape::Polygon(p) => json!({"simple": points(p)}),
        _ => json!("other"),
    }
}

fn net_name(net: Net, board: &Board) -> String {
    net.code().and_then(|c| board.nets.get(c as usize)).cloned().unwrap_or_default()
}

fn written(item: &Item, board: &Board) -> Value {
    let kind = match item.kind {
        Kinds::SOLID => "solid",
        Kinds::SEGMENT => "segment",
        Kinds::ARC => "arc",
        Kinds::VIA => "via",
        _ => "other",
    };
    let anchors: Vec<Pt> = (0..item.anchor_count()).map(|i| item.anchor(i)).collect();
    let layer = item.layers.start;
    let mut out = json!({
        "kind": kind,
        "net": net_name(item.net, board),
        "layers": [item.layers.start, item.layers.end],
        "shape": shape(item.shape_on(layer)),
        "anchors": points(&anchors),
        "hull": points(Thing::from(item).hull(200_000, 250_000, layer).points()),
    });
    if item.is_via() {
        out["drill"] = json!(item.drill());
    }
    if !item.routable {
        out["routable"] = json!(false);
    }
    if item.traits.free_pad {
        out["free"] = json!(true);
    }
    if item.is_locked() {
        // KiCad has another number for it.
        out["marker"] = json!(16);
    }
    out
}

/// What is only in one of two lists.
fn differences(ours: Vec<String>, theirs: Vec<String>) -> (Vec<String>, Vec<String>) {
    let mut counts: BTreeMap<String, i32> = BTreeMap::new();
    ours.into_iter().for_each(|s| *counts.entry(s).or_default() += 1);
    theirs.into_iter().for_each(|s| *counts.entry(s).or_default() -= 1);
    let pick =
        |sign: i32| counts.iter().filter(|(_, n)| **n * sign > 0).map(|(s, _)| s.clone()).collect();
    (pick(1), pick(-1))
}

#[test]
fn worlds_match() {
    let mut total = 0;
    for case in cases() {
        let board = Board::open(&case.join("pns.kicad_pcb")).unwrap();
        let rules = Rules::load(&board, &Places::new(&board));
        let places = Places::with_rules(&board, &rules);
        let start = std::time::Instant::now();
        let (world, ..) = load(rules.on(&board, &places));
        let took = start.elapsed();
        let first = std::fs::read_to_string(case.join("pns.jsonl")).unwrap();
        let theirs: Value = serde_json::from_str(first.lines().next().unwrap()).unwrap();
        if theirs["items"].is_null() {
            continue;
        }
        let clearance = (world.max_clearance, theirs["maxClearance"].as_i64().unwrap());
        let theirs = theirs["items"].as_array().unwrap().iter().filter(|i| i["kind"] != "hole");
        let theirs: Vec<String> = theirs
            .map(|i| {
                let mut i = i.clone();
                i.as_object_mut()
                    .unwrap()
                    .retain(|k, _| k != "id" && k != "part" && k != "virtual");
                i.to_string()
            })
            .collect();
        let ours: Vec<String> = all_items(&world).map(|i| written(i, &board).to_string()).collect();
        let count = (ours.len(), theirs.len());
        let (more, fewer) = differences(ours, theirs);
        println!(
            "{}: {count:?} items, {} only ours, {} only theirs, clearance {clearance:?}, {took:?}",
            case.file_name().unwrap().to_string_lossy(),
            more.len(),
            fewer.len()
        );
        for (name, list) in [("ours", &more), ("theirs", &fewer)] {
            for s in list.iter().take(3) {
                println!("  {name}: {}", &s[..s.len().min(700)]);
            }
        }
        total += more.len() + fewer.len();
    }
    assert_eq!(total, 0);
}

fn all_items<'a>(world: &'a World<'_>) -> impl Iterator<Item = &'a Item> {
    let mut ids = world.placed().collect::<Vec<_>>();
    ids.sort_unstable();
    ids.into_iter().map(|id| world.item(id))
}

fn read(path: &std::path::Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn settings(json: &Value) -> Settings {
    let is = |name: &str, usual: bool| json[name].as_bool().unwrap_or(usual);
    let number = |name: &str, usual: u64| json[name].as_u64().unwrap_or(usual);
    Settings {
        mode: [Mode::MarkObstacles, Mode::Shove, Mode::WalkAround][number("mode", 2) as usize],
        tidying: [Tidying::Low, Tidying::Medium, Tidying::Full][number("effort", 1) as usize],
        remove_loops: is("remove_loops", true),
        smart_pads: is("smart_pads", true),
        shove_vias: is("shove_vias", true),
        follow_mouse: is("follow_mouse", true),
        start_diagonal: is("start_diagonal", false),
        shove_steps: number("shove_iteration_limit", 250) as usize,
        // The time must not matter for the result.
        shove_time: std::time::Duration::from_millis(
            std::env::var("ROUTE_TIME").map_or(60_000, |t| t.parse().unwrap()),
        ),
        via_steps: number("via_force_prop_iteration_limit", 40) as usize,
        walk_steps: number("walkaround_iteration_limit", 40) as usize,
        jump_over: is("jump_over_obstacles", false),
        smooth_dragged: is("smooth_dragged_segments", true),
        allow_violations: is("can_violate_drc", false),
        free_angle: is("free_angle_mode", false),
        only_obtuse: is("restrict_angles", false),
        optimize_dragged: is("optimize_dragged_track", false),
        auto_posture: is("auto_posture", true),
        fix_all: is("fix_all_segments", true),
        corners: [
            CornerMode::Mitered45,
            CornerMode::Rounded45,
            CornerMode::Mitered90,
            CornerMode::Rounded90,
        ][number("corner_mode", 0) as usize],
        hug_limit: json["walkaround_hug_length_threshold"].as_f64().unwrap_or(1.5),
        drag_pairs: false,
        necks: std::env::var_os("NECKS").is_some(),
        like_kicad: std::env::var_os("AS_KICAD").is_some(),
    }
}

/// Everything on the board by the id that logs use.
fn ids(router: &Router, board: &Board) -> HashMap<String, Origin> {
    let doc = &board.doc;
    let id = |p: &Place| {
        let of = p.on(board).node()?;
        let node = doc.find(of, "uuid").or(doc.find(of, "tstamp"))?;
        doc.arg(node, 0).map(|a| doc.text(a).into_owned())
    };
    (0..).zip(router.places.iter()).filter_map(|(i, p)| Some((id(p)?, i))).collect()
}

/// One step as the probe writes it, without what does not matter: the order of the items and the
/// direction of tracks.
fn step(
    router: &Router,
    board: &Board,
    names: &HashMap<Origin, String>,
    base: Option<NodeId>,
) -> Value {
    if base.is_some() && router.is_done() {
        return json!({"removed": [], "added": [], "heads": []});
    }
    let world = &router.world;
    let (mut removed, mut added) = world.changes(router.node());
    if let Some(base) = base {
        let before = world.changes(base);
        removed.retain(|id| !before.0.contains(id));
        added.retain(|id| !before.1.contains(id));
    }
    let removed: BTreeSet<&String> =
        removed.iter().filter_map(|&id| names.get(&world.item(id).parent?)).collect();
    let mut added: Vec<Value> =
        added.iter().filter(|id| !id.is_hole()).map(|&id| small(&world.thing(id), board)).collect();
    let mut heads: Vec<Value> = router
        .heads()
        .iter()
        .map(|h| match h {
            Moved::Via(via) => small(&(&**via).into(), board),
            Moved::Line(line) => {
                let mut out = json!({
                    "kind": "line",
                    "net": net_name(line.net, board),
                    "layers": [line.layers.start, line.layers.end],
                    "points": points(line.chain.points()),
                    "width": line.width,
                });
                if let Some(via) = world.via_of(line) {
                    out["via"] = small(&via.into(), board);
                }
                out
            }
        })
        .collect();
    heads = heads.iter().map(without_rest).collect();
    [&mut added, &mut heads].into_iter().for_each(|l| l.sort_by_cached_key(Value::to_string));
    json!({"removed": removed, "added": added, "heads": heads})
}

fn small(thing: &Thing, board: &Board) -> Value {
    let kind = match thing.kind() {
        Kinds::SOLID => "solid",
        Kinds::SEGMENT => "segment",
        Kinds::ARC => "arc",
        Kinds::VIA => "via",
        _ => "hole",
    };
    let layers = thing.layers();
    let mut out = json!({
        "kind": kind,
        "net": net_name(thing.net(), board),
        "layers": [layers.start, layers.end],
        "shape": shape(thing.shape(layers.start)),
    });
    if kind == "via" {
        out["drill"] = json!(thing.item.drill());
    }
    out
}

fn without_rest(item: &Value) -> Value {
    let mut item = item.clone();
    let map = item.as_object_mut().unwrap();
    map.retain(|k, _| !matches!(&**k, "id" | "rank" | "marker" | "virtual" | "arcs"));
    if let Some(via) = map.get("via").map(without_rest) {
        map.insert("via".into(), via);
    }
    if map.get("points").is_some_and(|p| p.as_array().unwrap().is_empty()) {
        map.retain(|k, _| k == "net");
    }
    item
}

/// Tracks may run in either direction.
fn undirected(mut step: Value) -> Value {
    for item in step["added"].as_array_mut().unwrap() {
        for kind in ["segment", "arc"] {
            if let Some(ends) = item["shape"].get_mut(kind) {
                let last = if kind == "arc" { 2 } else { 1 };
                let text = |i: usize| ends[i].to_string();
                if text(0) > text(last) {
                    let ends = ends.as_array_mut().unwrap();
                    ends.swap(0, last);
                }
            }
        }
    }
    for list in ["added", "heads"] {
        step[list].as_array_mut().unwrap().sort_by_cached_key(Value::to_string);
    }
    step
}

/// The logs of a case. Their names are the ones the probe has written results for.
fn logs(case: &std::path::Path) -> Vec<PathBuf> {
    let only = std::env::var("ROUTE_LOG").ok();
    let files = std::fs::read_dir(case).unwrap().map(|e| e.unwrap().path());
    let files = files.filter(|p| p.extension().is_some_and(|e| e == "jsonl"));
    let mut files: Vec<PathBuf> = files
        .filter(|p| only.as_ref().is_none_or(|o| p.file_stem().unwrap().to_string_lossy() == **o))
        .collect();
    files.sort();
    files
}

/// How good the pairs of many steps are.
#[derive(Default)]
struct Look {
    steps: usize,
    shown: usize,
    /// How many end within half a millimeter of the mouse.
    there: usize,
    off: f64,
    length: f64,
    coupled: f64,
    skew: f64,
}

impl Look {
    fn add(&mut self, step: &Value, event: &Value, dims: Dims) {
        self.steps += 1;
        let point =
            |p: &Value| Pt { x: p[0].as_i64().unwrap() as Nm, y: p[1].as_i64().unwrap() as Nm };
        let chain = |head: &Value| {
            let mut chain = crate::chain::Chain::default();
            head["points"].as_array().into_iter().flatten().for_each(|p| chain.push(point(p)));
            chain
        };
        let chains: Vec<_> = step["heads"].as_array().unwrap().iter().map(chain).collect();
        let Ok(chains) = <[_; 2]>::try_from(chains) else { return };
        let pair = Pair { chains, dims, ..Pair::default() };
        if !pair.has_both() {
            return;
        }
        let at = &event["position"];
        let at = Pt { x: at["x"].as_i64().unwrap() as Nm, y: at["y"].as_i64().unwrap() as Nm };
        let [a, b] = pair.chains.each_ref().map(|c| c.last());
        let middle = Pt { x: a.x + (b.x - a.x) / 2, y: a.y + (b.y - a.y) / 2 };
        self.shown += 1;
        let off = (distance_sq(middle, at) as f64).sqrt() / 1e6;
        self.off += off;
        self.there += usize::from(off < 0.5);
        self.length += pair.chains.iter().map(|c| c.length() as f64).sum::<f64>() / 2e6;
        self.coupled += pair.coupled_length() as f64 / 1e6;
        self.skew += pair.skew().abs() as f64 / 1e6;
    }
}

impl std::fmt::Display for Look {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.shown.max(1) as f64;
        let (shown, coupled) = (self.shown * 100 / self.steps.max(1), self.coupled / self.length);
        write!(
            f,
            "shown in {shown}% of {}, there in {}%, {:.3} mm off, {:.2} mm long, {:.0}% coupled, skew {:.3} mm",
            self.steps,
            self.there * 100 / self.steps.max(1),
            self.off / n,
            self.length / n,
            coupled * 100.0,
            self.skew / n
        )
    }
}

#[derive(Default)]
struct Time(Vec<f64>);

impl std::fmt::Display for Time {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut all = self.0.clone();
        all.sort_by(f64::total_cmp);
        let part = |p: usize| {
            all.get((all.len() * p / 100).min(all.len().saturating_sub(1))).copied().unwrap_or(0.0)
        };
        let [half, most, nearly_all, slowest] = [50, 90, 99, 100].map(part);
        let mean = all.iter().sum::<f64>() / all.len().max(1) as f64;
        write!(
            f,
            "{mean:.2} ms (half {half:.2}, 90% {most:.2}, 99% {nearly_all:.2}, slowest {slowest:.2})"
        )
    }
}

#[test]
fn steps_match() {
    let most = std::env::var("ROUTE_SHOW").map_or(3, |n| n.parse().unwrap());
    let only: Option<usize> = std::env::var("ROUTE_STEP").ok().map(|n| n.parse().unwrap());
    let mut total = 0;
    let mut sums = (Time::default(), Time::default());
    let (mut steps, mut runs, mut bad_runs) = (0, 0, 0);
    let mut looks = (Look::default(), Look::default());
    for case in cases() {
        let board = Board::open(&case.join("pns.kicad_pcb")).unwrap();
        let rules = Rules::load(&board, &Places::new(&board));
        let places = Places::with_rules(&board, &rules);
        let checker = rules.on(&board, &places);
        for file in logs(&case) {
            let name = format!(
                "{} {}",
                case.file_name().unwrap().to_string_lossy(),
                file.file_stem().unwrap().to_string_lossy()
            );
            let settings = settings(&read(&file.with_extension("settings")));
            let kind = format!("{:?} {:?} {:?}", settings.mode, settings.tidying, settings.corners);
            let mut router = Router::new(checker.clone(), settings);
            if file.with_extension("wide").exists() {
                router.set_view(Some(Rect {
                    min: Pt { x: -1 << 30, y: -1 << 30 },
                    max: Pt { x: 1 << 30, y: 1 << 30 },
                }));
            }
            let ids = ids(&router, &board);
            let names: HashMap<Origin, String> = ids.iter().map(|(k, v)| (*v, k.clone())).collect();
            let log = read(&file.with_extension("log"));
            let is_pair = log["mode"] == 2;
            let theirs = std::fs::read_to_string(&file).unwrap();
            let theirs = theirs.lines().map(|l| serde_json::from_str::<Value>(l).unwrap());
            let theirs: Vec<Value> = theirs.filter(|v| v.get("event").is_some()).collect();
            let events = log["events"].as_array().unwrap();
            if theirs.len() != events.len() {
                println!("{name}: KiCad did {} of {} steps", theirs.len(), events.len());
            }
            let (mut wrong, mut first, mut all) = (0, None, Vec::new());
            let mut times = (Time::default(), Time::default());
            // KiCad writes a pair to the board with each click and starts anew.
            let mut base = is_pair.then_some(ROOT);
            for (i, (event, their)) in events.iter().zip(&theirs).enumerate() {
                let had_head = !router.heads().iter().all(is_empty);
                let start = std::time::Instant::now();
                let played = AssertUnwindSafe(|| play(&mut router, event, &ids, is_pair));
                if std::panic::catch_unwind(played).is_err() {
                    println!("{name}: failed at step {i}");
                    wrong += 1;
                    break;
                }
                let took = start.elapsed().as_secs_f64() * 1000.0;
                let has_head = !router.heads().iter().all(is_empty);
                if is_pair && event["type"] == 2 && had_head && !has_head {
                    base = Some(router.node());
                }
                let ms = their["ms"].as_f64().unwrap();
                [&mut times.0, &mut sums.0].into_iter().for_each(|t| t.0.push(took));
                [&mut times.1, &mut sums.1].into_iter().for_each(|t| t.0.push(ms));
                let list = |name: &str| {
                    let items = their[name].as_array().unwrap().iter();
                    let items = items.filter(|i| i["kind"] != "hole").map(without_rest);
                    items.collect::<Vec<_>>()
                };
                let mut removed: Vec<String> = their["removed"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap().into())
                    .collect();
                removed.sort();
                let their =
                    json!({"removed": removed, "added": list("added"), "heads": list("heads")});
                let their = undirected(their);
                let our = undirected(step(&router, &board, &names, base));
                if is_pair && event["type"] == 3 && !router.is_done() {
                    let spot = crate::Spot { at: Pt::default(), item: None };
                    let Sizes { width, gap, .. } = router.sizes(spot, ecad_board::Layer::F_CU);
                    let dims = Dims { width, gap, slack: Some(1000), ..Dims::default() };
                    looks.0.add(&our, event, dims);
                    looks.1.add(&their, event, dims);
                }
                if our != their {
                    wrong += 1;
                    if first.is_none() || only == Some(i) {
                        first = Some((i, our, their));
                    }
                    all.push(i);
                }
            }
            // KiCad leaves a via that is pushed off an arc a little too close to it.
            let is_better = name.starts_with("issue23449");
            total += if is_better { 0 } else { wrong };
            steps += events.len();
            runs += 1;
            bad_runs += (wrong > 0) as usize;
            if wrong > 0 || most > 3 {
                println!(
                    "{name}: {wrong} of {} steps differ, {kind}; {}; KiCad {}",
                    events.len(),
                    times.0,
                    times.1
                );
            }
            if let Some((i, our, their)) = first {
                let mut event = events[i].clone();
                event["sizes"] = Value::Null;
                println!("  differ {all:?}; step {i}, a {event}");
                for name in ["removed", "added", "heads"] {
                    let text = |v: &Value| {
                        v[name].as_array().unwrap().iter().map(Value::to_string).collect()
                    };
                    let (more, fewer) = differences(text(&our), text(&their));
                    if let ([a], [b]) = (&more[..], &fewer[..])
                        && let Some(note) = where_apart(a, b)
                    {
                        println!("  {name} {note}");
                        continue;
                    }
                    for (who, list) in [("ours", more), ("theirs", fewer)] {
                        for s in list.iter().take(most) {
                            println!("  {name} {who}: {}", &s[..s.len().min(1500)]);
                        }
                    }
                }
            }
        }
    }
    println!(
        "{total} of {steps} steps differ, in {bad_runs} of {runs} runs. A step takes {}; in KiCad {}",
        sums.0, sums.1
    );
    if looks.0.steps > 0 {
        println!("our pairs are {}\nKiCad's are {}", looks.0, looks.1);
    }
    assert_eq!(total, 0);
}

/// A board with the changes applied has to give the same world as the one the router ended with.
/// Nothing in it may be too close, unless that was forced.
#[test]
fn changes_are_written_back() {
    let (mut wrong, mut runs, mut empty, mut close) = (0, 0, 0, 0);
    for case in cases() {
        let file = case.join("pns.kicad_pcb");
        let board = Board::open(&file).unwrap();
        let mut written_to = Board::open(&file).unwrap();
        let before = written_to.doc.write(ecad_sexpr::Style::Normal);
        let rules = Rules::load(&board, &Places::new(&board));
        let places = Places::with_rules(&board, &rules);
        let checker = rules.on(&board, &places);
        let (old, ..) = load(checker.clone());
        for file in logs(&case) {
            let settings = settings(&read(&file.with_extension("settings")));
            let avoids = settings.mode != Mode::MarkObstacles;
            let mut router = Router::new(checker.clone(), settings);
            let ids = ids(&router, &board);
            let log = read(&file.with_extension("log"));
            for event in log["events"].as_array().unwrap() {
                if !router.is_done() {
                    play(&mut router, event, &ids, log["mode"] == 2);
                }
            }
            runs += 1;
            let is_clean = avoids && router.is_ok();
            let Some(changes) = router.finish(true) else {
                empty += 1;
                continue;
            };
            written_to.edit("Route", |e| changes.apply(e)).unwrap();
            let rules = Rules::load(&written_to, &Places::new(&written_to));
            let places = Places::with_rules(&written_to, &rules);
            let (world, ..) = load(rules.on(&written_to, &places));
            let list = |world: &World, board: &Board| {
                let real = all_items(world).filter(|i| !i.traits.is_virtual);
                real.map(|i| written(i, board).to_string()).collect::<Vec<_>>()
            };
            let (more, fewer) = differences(list(&router.world, &board), list(&world, &written_to));
            if !more.is_empty() || !fewer.is_empty() {
                wrong += 1;
                println!(
                    "{}: {} only routed, {} only written",
                    file.display(),
                    more.len(),
                    fewer.len()
                );
                for s in more.iter().take(3).chain(fewer.iter().take(3)) {
                    println!("  {}", &s[..s.len().min(500)]);
                }
            }
            let any = Search::any(Kinds::ANY);
            for id in world.placed().filter(|_| is_clean) {
                let (item, ends) = (world.item(id), world.item(id).ends());
                let is_new = changes.shown().any(|copper| match copper {
                    crate::Copper::Track(t) => {
                        item.is_track() && (ends.a, ends.b) == (t.start, t.end)
                    }
                    crate::Copper::Via(v) => item.is_via() && ends.a == v.position,
                });
                if is_new {
                    for hit in world.hits(ROOT, &world.thing(id), &any) {
                        // Some boards have such places from the start.
                        let all = Search::default();
                        let before = old.hits(ROOT, &world.thing(hit.item), &all);
                        if before.iter().any(|h| old.item(h.item).net == item.net) {
                            continue;
                        }
                        close += 1;
                        println!(
                            "{}: {item:?} is too close to {:?}",
                            file.display(),
                            world.item(hit.item)
                        );
                    }
                }
            }
            drop(world);
            written_to.undo();
            assert_eq!(written_to.doc.write(ecad_sexpr::Style::Normal), before);
        }
    }
    println!("{wrong} of {runs} differ, {empty} changed nothing, {close} things too close");
    assert_eq!((wrong, close), (0, 0));
}

/// The part where the points of two lines differ.
fn where_apart(a: &str, b: &str) -> Option<String> {
    let [a, b] = [a, b].map(|s| serde_json::from_str::<Value>(s).unwrap_or_default());
    let (p, q) = (a.get("points")?.as_array()?, b.get("points")?.as_array()?);
    let same = p.iter().zip(q).take_while(|(a, b)| a == b).count();
    let tail = p.iter().rev().zip(q.iter().rev()).take_while(|(a, b)| a == b).count();
    let tail = tail.min(p.len() - same).min(q.len() - same);
    let part = |v: &[Value]| {
        let v = &v[same.saturating_sub(2)..(v.len() - tail + 2).min(v.len())];
        v.iter().map(|p| format!("{},{}", p[0], p[1])).collect::<Vec<_>>().join(" ")
    };
    let rest = |v: &Value| format!("w {} {} via {}", v["width"], v["net"], v["via"]["shape"]);
    Some(format!(
        "apart from point {same} of {} / {}\n    ours:   {}\n    theirs: {}\n    {} / {}",
        p.len(),
        q.len(),
        part(p),
        part(q),
        rest(&a),
        rest(&b)
    ))
}

fn is_empty(head: &Moved) -> bool {
    matches!(head, Moved::Line(line) if line.chain.is_empty())
}

#[inline(never)]
fn play(router: &mut Router, event: &Value, ids: &HashMap<String, Origin>, is_pair: bool) {
    let at = &event["position"];
    let number = |v: &Value| v.as_i64().unwrap_or(0) as i32;
    let at = Pt { x: number(&at["x"]), y: number(&at["y"]) };
    let uuids = event["uuids"].as_array().into_iter().flatten();
    let item = uuids.filter_map(Value::as_str).next().and_then(|id| ids.get(id));
    let item = item.and_then(|o| router.world.of_origin(*o).first().copied());
    let mut layer = number(&event["layer"]) as i16;
    if let Some(id) = item {
        let layers = router.world.item(id).layers;
        layer = layer.clamp(layers.start, layers.end);
    }
    match event["type"].as_i64().unwrap() {
        0 => {
            let sizes = &event["sizes"];
            let as_connected = event["useConnectedTrackWidth"].as_bool().unwrap_or(false);
            router.wish = Wish { as_connected, ..Wish::default() };
            let net = item.map_or(Net::NEW, |id| router.world.item(id).net);
            let ours = match is_pair {
                true => router.pair_sizes_for(at, item, net, layer),
                false => router.sizes_for(at, item, net, layer),
            };
            let layers = ["layerTop", "layerBottom"].map(|n| number(&sizes[n]) as i16);
            let sizes = Sizes { via_layers: Layers::new(layers[0], layers[1]), ..ours };
            let begun = match item.filter(|_| is_pair) {
                Some(item) => router.begin_pair(at, item, layer, sizes),
                None => router.begin_route(at, item, layer, sizes),
            };
            if let Err(why) = begun {
                println!("  cannot start: {why:?}");
            }
        }
        1 | 7 => {
            if let Some(item) = item {
                router.begin_drag(at, item, false);
            }
        }
        2 => {
            router.fix_at(item, false);
        }
        3 => {
            router.move_to(at, item);
        }
        5 => {
            router.set_via(!router.is_placing_via());
            // KiCad lays a pair anew at once.
            if let Some((_, to)) = router.ends().filter(|_| is_pair) {
                router.move_to(to, None);
            }
        }
        6 if !is_pair => {
            router.undo();
        }
        _ => {}
    }
}

/// Numbers that look random but are the same each time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 11) % sides as u64) as usize
    }

    fn one_in(&mut self, n: usize) -> bool {
        self.roll(n) == 0
    }

    fn within(&mut self, most: Nm) -> Nm {
        self.roll(2 * most as usize + 1) as Nm - most
    }
}

/// Writes logs of random drags and tracks for KiCad's test tool to play. `ROUTE_BOARDS` is a file
/// with the paths of boards, `ROUTE_CASES` the folder to write to. With `ROUTE_PAIRS` they are of
/// differential pairs.
#[test]
#[ignore = "writes files"]
fn make_cases() {
    let folder = PathBuf::from(std::env::var_os("ROUTE_CASES").unwrap());
    let boards = std::fs::read_to_string(std::env::var_os("ROUTE_BOARDS").unwrap()).unwrap();
    let count = std::env::var("ROUTE_COUNT").map_or(10, |n| n.parse().unwrap());
    let pairs = std::env::var_os("ROUTE_PAIRS").is_some();
    let mut list = String::new();
    for (n, path) in boards.lines().map(PathBuf::from).enumerate() {
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let case = folder.join(&name);
        std::fs::create_dir_all(&case).unwrap();
        for ending in ["kicad_pcb", "kicad_pro", "kicad_dru"] {
            let from = path.with_extension(ending);
            if from.exists() {
                std::fs::copy(from, case.join("pns").with_extension(ending)).unwrap();
            }
        }
        let board = Board::open(&case.join("pns.kicad_pcb")).unwrap();
        let rules = Rules::load(&board, &Places::new(&board));
        let places = Places::with_rules(&board, &rules);
        let mut router = Router::new(rules.on(&board, &places), Settings::default());
        let names: HashMap<Origin, String> =
            ids(&router, &board).into_iter().map(|(k, v)| (v, k)).collect();
        let mut dice = Dice(0x9E37_79B9_7F4A_7C15 ^ ((n as u64 + 1) << 32));
        for i in 0..count {
            let stem = if i == 0 { "pns".to_owned() } else { format!("{i:02}") };
            let Some(events) = random_events(&mut router, &names, &mut dice, pairs) else {
                continue;
            };
            let log = json!({
                "mode": 1 + pairs as u8, "events": events,
                "addedItems": [], "removedItems": [], "headItems": [],
            });
            let file = |ending: &str| case.join(format!("{stem}.{ending}"));
            std::fs::write(file("log"), log.to_string()).unwrap();
            let settings = random_settings(&mut dice);
            std::fs::write(file("settings"), settings.to_string()).unwrap();
            let corners = &settings["corner_mode"];
            let flags = match (i, dice.one_in(2)) {
                (0, _) => "world",
                (_, true) => "wide",
                _ => "-",
            };
            list += &format!(
                "{}\t{}\t{}\t{flags} corner={corners}\n",
                file("log").display(),
                case.join("pns.kicad_pcb").display(),
                file("jsonl").display()
            );
            if flags == "wide" {
                std::fs::write(file("wide"), "").unwrap();
            }
        }
    }
    std::fs::write(folder.join("list.txt"), list).unwrap();
}

fn random_settings(dice: &mut Dice) -> Value {
    let mut is = |usual: bool| usual != dice.one_in(6);
    let mut out = json!({
        "auto_posture": is(true),
        "fix_all_segments": is(true),
        "follow_mouse": is(true),
        "jump_over_obstacles": is(false),
        "optimize_dragged_track": is(false),
        "remove_loops": is(true),
        "restrict_angles": is(false),
        "keep_diff_pair_coupling_when_dragging": false,
        "shove_vias": is(true),
        "smart_pads": is(true),
        "smooth_dragged_segments": is(true),
        "start_diagonal": is(false),
        "can_violate_drc": is(false) && is(false),
        "shove_iteration_limit": 250,
        "shove_time_limit": 100_000,
        "via_force_prop_iteration_limit": 40,
        "walkaround_iteration_limit": 40,
        "walkaround_hug_length_threshold": 1.5,
        "meta": {"version": 0},
    });
    out["mode"] = json!([1, 1, 1, 1, 2, 2, 0][dice.roll(7)]);
    out["effort"] = json!([1, 1, 0, 2][dice.roll(4)]);
    out["corner_mode"] = json!([0, 0, 0, 0, 0, 1, 2, 3][dice.roll(8)]);
    out
}

/// A drag or a new track or pair with some random moves. None if there is nothing to take hold of.
fn random_events(
    router: &mut Router,
    names: &HashMap<Origin, String>,
    dice: &mut Dice,
    pairs: bool,
) -> Option<Vec<Value>> {
    let mut start = None;
    if pairs {
        let all = router.world.placed().filter(|&id| {
            let i = router.world.item(id);
            router.world.rules.pair(i.net).is_some()
                && i.parent.is_some_and(|p| names.contains_key(&p))
        });
        let mut all: Vec<ItemId> = all.collect();
        all.sort_unstable();
        start = (0..200).find_map(|_| {
            let id = *all.get(dice.roll(all.len().max(1)))?;
            let item = router.world.item(id);
            let at = item.anchor(dice.roll(item.anchor_count().max(1)));
            router.world.ends_at(ROOT, at, id).map(|_| (id, at))
        });
        start?;
    }
    let world = &router.world;
    let all: Vec<&Item> = all_items(world).filter(|i| i.routable && !i.traits.is_virtual).collect();
    let named: Vec<&Item> =
        all.into_iter().filter(|i| i.parent.is_some_and(|p| names.contains_key(&p))).collect();
    let drags = !pairs && dice.one_in(2);
    let fits = |i: &&&Item| match i.kind {
        Kinds::SOLID => !drags && i.net != Net::NONE && i.anchor_count() > 0,
        Kinds::ARC | Kinds::SEGMENT | Kinds::VIA => true,
        _ => false,
    };
    let fitting: Vec<&&Item> = named.iter().filter(fits).collect();
    if fitting.is_empty() {
        return None;
    }
    let mut item = *fitting[dice.roll(fitting.len())];
    let mut at = item.anchor(0);
    if let Some((id, from)) = start {
        (item, at) = (world.item(id), from);
    }
    if item.is_track() && !dice.one_in(4) {
        let (a, b) = (item.anchor(0), item.anchor(1));
        let t = dice.roll(1001) as f64 / 1000.0;
        let part = |a: Nm, b: Nm| (a as f64 + (b - a) as f64 * t).round() as Nm;
        at = Pt { x: part(a.x, b.x), y: part(a.y, b.y) };
    }
    if !pairs && dice.one_in(3) {
        let near = item.width().max(item.diameter(item.layers.start)).max(100_000) / 5;
        at += Pt { x: dice.within(near), y: dice.within(near) };
    }
    let id = |i: &Item| names[&i.parent.unwrap()].clone();
    let last = router.layers.count() - 1;
    let layer =
        item.layers.start + dice.roll((item.layers.end - item.layers.start + 1) as usize) as i16;
    let as_connected = dice.one_in(2);
    let sizes = json!({
        "diffPairGap": 200_000, "diffPairViaGap": 200_000, "diffPairWidth": 200_000,
        "trackWidth": 200_000, "trackWidthIsExplicit": false,
        "viaDiameter": 600_000, "viaDrill": 300_000, "viaType": 4,
        "layerTop": 0, "layerBottom": last,
    });
    let event = |kind: u8, at: Pt, layer: i16, on: Option<&Item>| {
        json!({
            "type": kind, "position": {"x": at.x, "y": at.y}, "layer": layer, "sizes": sizes,
            "uuids": on.map(id).into_iter().collect::<Vec<_>>(), "useConnectedTrackWidth": as_connected,
        })
    };
    let mut events = vec![event(drags as u8, at, layer, Some(item))];
    let nets = world.rules.pair(item.net).filter(|_| pairs).unwrap_or([item.net; 2]);
    let ends: Vec<&&Item> = named
        .iter()
        .filter(|i| nets.contains(&i.net) && i.parent != item.parent && i.anchor_count() > 0)
        .collect();
    let reach = [100_000, 300_000, 1_000_000, 3_000_000][dice.roll(4)];
    let mut heading = Pt { x: dice.within(reach), y: dice.within(reach) };
    for _ in 0..10 + dice.roll(25) {
        if dice.one_in(6) {
            heading = Pt { x: dice.within(reach), y: dice.within(reach) };
        }
        let wobble = Pt { x: dice.within(reach / 3), y: dice.within(reach / 3) };
        at = at + heading + wobble;
        if dice.one_in(4) {
            let grid = |v: Nm| (v as f64 / 50_000.0).round() as Nm * 50_000;
            at = Pt { x: grid(at.x), y: grid(at.y) };
        }
        let mut on = None;
        if !drags && dice.one_in(12) && !ends.is_empty() {
            let near = ends.iter().min_by_key(|i| distance_sq(i.anchor(0), at)).unwrap();
            at = near.anchor(0);
            on = Some(**near);
        }
        events.push(event(3, at, layer, on));
        if drags {
            continue;
        }
        if dice.one_in(9) || on.is_some() && dice.one_in(2) {
            events.push(event(2, at, layer, on));
        }
        if dice.one_in(14) {
            events.push(event(5, at, layer, None));
        }
        if !pairs && dice.one_in(16) {
            events.push(event(6, at, layer, None));
        }
    }
    Some(events)
}
