//! Makes tracks longer on real boards, where KiCad's length tuning was used before.

use ecad_board::{Board, NetId, Track};
use ecad_drc::Kind;
use ecad_geom::Pt;
use ecad_route::{
    Mode, Pattern, Place, Purpose, Reason, Router, SavedShape, Settings, Task, Tuning,
};
use ecad_rules::Rules;
use ecad_shape::{ArcLine, Places};
use std::time::{Duration, Instant};

/// Things that are too close, that are not connected, and loose ends.
fn faults(board: &Board) -> [Vec<String>; 3] {
    let close = [
        Kind::Clearance,
        Kind::ShortingItems,
        Kind::TracksCrossing,
        Kind::HoleClearance,
        Kind::CopperEdgeClearance,
        Kind::ItemsNotAllowed,
    ];
    let mut board = board.clone();
    let poured = ecad_fill::refill(board.clone());
    board.edit("Fill zones", |e| poured.store(e)).unwrap();
    let found = ecad_drc::check(board, true).findings;
    let is_fill = |f: &ecad_drc::Finding<Kind>| f.items.iter().any(|i| i.name.contains("one"));
    let those = |kinds: &[Kind]| {
        let found = found.iter().filter(|f| kinds.contains(&f.kind) && !is_fill(f));
        let tell = |f: &ecad_drc::Finding<Kind>| {
            let items: Vec<&str> = f.items.iter().map(|i| &*i.name).collect();
            let (x, y) = (f64::from(f.at.x) / 1e6, f64::from(f.at.y) / 1e6);
            format!("{} {} at {x:.3},{y:.3}", f.message, items.join(" / "))
        };
        found.map(tell).collect()
    };
    [those(&close), those(&[Kind::UnconnectedItems]), those(&[Kind::TrackDangling])]
}

fn long(t: &Track) -> f64 {
    t.arc().map_or(t.start.distance(t.end), |a| ArcLine::new(a, t.width).length())
}

fn length_of(board: &Board, net: NetId) -> f64 {
    board.tracks.iter().filter(|t| t.net == net).map(long).sum()
}

/// How far tracks go from a straight line.
fn height(points: impl Iterator<Item = Pt>, base: [Pt; 2]) -> f64 {
    let v = (base[1] - base[0]).vec();
    points.map(|p| v.cross((p - base[0]).vec()).abs() / v.length()).fold(0.0, f64::max) / 1e6
}

#[derive(Default)]
struct Sums {
    count: usize,
    enough: usize,
    skipped: usize,
    wanted: f64,
    got: f64,
    times: Vec<Duration>,
    /// Pieces and height of KiCad's shapes and ours, where ours are long enough.
    pieces: [usize; 2],
    height: [f64; 2],
    worse: [usize; 3],
}

impl Sums {
    fn line(&mut self) -> String {
        self.times.sort_unstable();
        let part = |part: usize| {
            self.times.get((self.times.len().max(1) - 1) * part / 100).copied().unwrap_or_default()
        };
        let each = |x: f64| x / self.enough.max(1) as f64;
        format!(
            "{} of {} are long enough ({} skipped), {:.2} of {:.2} mm. Pieces: KiCad {:.1}, ours \
             {:.1}. Height: KiCad {:.2} mm, ours {:.2}. {:?} new faults (too close, open, loose). \
             Time: half {:.1?}, 90% {:.1?}, {:.1?}",
            self.enough,
            self.count,
            self.skipped,
            self.got,
            self.wanted,
            each(self.pieces[0] as f64),
            each(self.pieces[1] as f64),
            each(self.height[0]),
            each(self.height[1]),
            self.worse,
            part(50),
            part(90),
            part(100)
        )
    }

    fn add(&mut self, other: Sums) {
        self.count += other.count;
        self.enough += other.enough;
        self.skipped += other.skipped;
        self.wanted += other.wanted;
        self.got += other.got;
        for k in 0..2 {
            self.pieces[k] += other.pieces[k];
            self.height[k] += other.height[k];
        }
        for k in 0..3 {
            self.worse[k] += other.worse[k];
        }
        self.times.extend(other.times);
    }
}

/// `ROUTE_BOARDS` is a list of files. Takes each shape of KiCad off the board and makes the track
/// as long as it was again, somewhere along its way, or with `ROUTE_THERE` where it was. With
/// `ROUTE_LIKE` the shapes have the settings that KiCad's had. `ROUTE_PATTERN` is one of accordion,
/// trombone and sawtooth, `ROUTE_PUSH` pushes others aside, `ROUTE_SHOW` lists the shapes, and
/// `ROUTE_CHECK` runs the design checks on the boards. `ROUTE_OUT` is a folder for the results.
#[test]
#[ignore = "needs boards"]
fn makes_tracks_as_long_as_they_were() {
    let files = std::env::var("ROUTE_BOARDS").expect("ROUTE_BOARDS lists boards");
    let has = |name: &str| std::env::var_os(name).is_some();
    let pattern = match std::env::var("ROUTE_PATTERN").as_deref() {
        Ok("accordion") => Pattern::Accordion,
        Ok("trombone") => Pattern::Trombone,
        Ok("sawtooth") => Pattern::Sawtooth,
        _ => Pattern::Auto,
    };
    let mode = if has("ROUTE_PUSH") { Mode::Shove } else { Mode::WalkAround };
    let mut all = Sums::default();
    for file in files.lines().filter(|l| !l.is_empty()) {
        let original = Board::open(std::path::Path::new(file)).unwrap();
        let mut board = original.clone();
        let mut sums = Sums::default();
        let node_id = |b: &Board, s: &SavedShape| ecad_edit::id(&b.doc, s.node).unwrap();
        let ids: Vec<String> =
            SavedShape::all(&original).iter().map(|s| node_id(&original, s)).collect();
        for id in ids {
            let shape = SavedShape::all(&board).into_iter().find(|s| node_id(&board, s) == id);
            let shape = shape.unwrap();
            let Some(lines) = shape.lines(&board) else {
                sums.skipped += 1;
                continue;
            };
            let nets: Vec<NetId> = lines.iter().map(|l| l.0).collect();
            let old: Vec<Track> = shape.tracks.iter().map(|&i| board.tracks[i].clone()).collect();
            let before = length_of(&board, nets[0]);
            let new = board.edit("Take off", |e| shape.take_off(e)).unwrap();
            let straight = length_of(&board, nets[0]);
            let add = before - straight;
            let rules = Rules::load(&board, &Places::new(&board));
            let places = Places::with_rules(&board, &rules);
            let settings = Settings { mode, ..Settings::default() };
            let mut router = Router::new(rules.on(&board, &places), settings);
            let of_net = |net: NetId| -> Vec<Place> {
                let own = board.tracks.iter().enumerate();
                let own = own.filter(|(_, t)| t.net == net && new.contains(&t.node));
                own.map(|(i, _)| Place::Track(i as u32)).collect()
            };
            let base = [shape.bases[0][0], *shape.bases[0].last().unwrap()];
            let task = Task {
                tracks: router.items_of(&of_net(nets[0])),
                partner: nets.get(1).map(|&n| router.items_of(&of_net(n))).unwrap_or_default(),
                add: Some(add.round() as i32),
                within: has("ROUTE_THERE").then_some(base),
                keep: Vec::new(),
            };
            let mut tuning =
                if has("ROUTE_LIKE") { shape.tuning.clone() } else { Tuning::default() };
            tuning.pattern = match pattern {
                Pattern::Auto if shape.purpose == Purpose::Skew => Pattern::Sawtooth,
                pattern => pattern,
            };
            let clock = Instant::now();
            let is_enough = router.start_tuning(task, tuning.clone());
            sums.times.push(clock.elapsed());
            let shaped: Vec<_> = router.tuner().unwrap().shaped().cloned().collect();
            let changes = router.finish(false);
            drop(router);
            let reason = Reason {
                purpose: shape.purpose,
                wanted: [before as i64; 3],
                is_time: false,
                is_enough,
            };
            if let Some(changes) = &changes {
                board.edit("Tune", |e| changes.apply(e)).unwrap();
                let save = |e: &mut ecad_board::Edit| {
                    shaped
                        .iter()
                        .map(|s| s.save(e, &tuning, &reason))
                        .collect::<Result<Vec<_>, _>>()
                };
                assert!(board.edit_along("Tune", save).unwrap().iter().all(Option::is_some));
            }
            let got = length_of(&board, nets[0]) - straight;
            assert!(!is_enough || (got - add).abs() < 1000.0, "{got} {add}");
            sums.count += 1;
            sums.wanted += add / 1e6;
            sums.got += got / 1e6;
            let ours = shaped.iter().map(|s| f64::from(s.height)).fold(0.0, f64::max) / 1e6;
            let theirs = height(old.iter().map(|t| t.arc().map_or(t.start, |a| a.mid)), base);
            let kinds: Vec<_> = shaped.iter().map(|s| (s.pattern, s.points[0].len())).collect();
            if has("ROUTE_SHOW") {
                let at = |p: Pt| format!("{:.3},{:.3}", f64::from(p.x) / 1e6, f64::from(p.y) / 1e6);
                println!(
                    "  {} {:?} at {}: {:.3} of {:.3} mm, {ours:.2} high (KiCad {theirs:.2}), {kinds:?}",
                    board.nets[nets[0].0 as usize],
                    shape.purpose,
                    at(base[0]),
                    got / 1e6,
                    add / 1e6
                );
            }
            if is_enough {
                sums.enough += 1;
                sums.pieces[0] += old.iter().filter(|t| t.net == nets[0]).count();
                sums.pieces[1] += kinds.iter().map(|k| k.1 - 1).sum::<usize>();
                sums.height[0] += theirs;
                sums.height[1] += ours;
            }
        }
        if has("ROUTE_CHECK") {
            let (old, new) = (faults(&original), faults(&board));
            for k in 0..3 {
                let more: Vec<_> = new[k].iter().filter(|f| !old[k].contains(f)).collect();
                sums.worse[k] = new[k].len().saturating_sub(old[k].len());
                more.iter().take(20).for_each(|f| println!("    {f}"));
            }
        }
        if let Ok(folder) = std::env::var("ROUTE_OUT") {
            let name = std::path::Path::new(file).file_name().unwrap();
            std::fs::write(
                std::path::Path::new(&folder).join(name),
                board.doc.write(Default::default()),
            )
            .unwrap();
        }
        println!("{file}: {}", sums.line());
        all.add(sums);
    }
    println!("all: {}", all.line());
}

/// How many of the shapes on boards can be taken off again.
#[test]
#[ignore = "needs boards"]
fn shapes_can_be_taken_off() {
    for file in std::env::var("ROUTE_BOARDS").unwrap().lines().filter(|l| !l.is_empty()) {
        let board = Board::open(std::path::Path::new(file)).unwrap();
        let all = SavedShape::all(&board);
        let good = all.iter().filter(|s| s.lines(&board).is_some()).count();
        println!("{file}: {good} of {}", all.len());
        for s in all.iter().filter(|s| s.lines(&board).is_none()) {
            let tracks = || s.tracks.iter().map(|&i| &board.tracks[i]);
            let ends = tracks().flat_map(|t| [(t.net, t.start), (t.net, t.end)]);
            let alone = |e: &(NetId, Pt)| {
                tracks().filter(|t| t.net == e.0 && (t.start == e.1 || t.end == e.1)).count() == 1
            };
            println!(
                "  {:?} {:?}: {:?}",
                s.purpose,
                s.bases,
                ends.filter(alone).collect::<Vec<_>>()
            );
        }
    }
}
