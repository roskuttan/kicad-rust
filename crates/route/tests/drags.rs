//! Drags pairs and groups of tracks about on real boards.

use ecad_board::{Board, Layer, LayerSet, Track};
use ecad_drc::Kind;
use ecad_geom::{Pt, Vec2, pt};
use ecad_route::{Copper, Mode, Place, Pointer, Router, Settings, Spot};
use ecad_rules::Rules;
use ecad_shape::Places;
use std::time::{Duration, Instant};

const MM: f64 = 1e6;

/// Numbers that look random, but are the same each time.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }

    fn between(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.below(1 << 20) as f64 / f64::from(1 << 20)
    }
}

/// What a drag must not add: things that are too close, that are not connected, and loose ends.
/// Areas are filled again, but not by the same rules as the router's, so they only count for what
/// is connected. Teardrops are as they were before, and don't count.
fn faults(board: &Board) -> [Vec<String>; 3] {
    let close = [
        Kind::Clearance,
        Kind::ShortingItems,
        Kind::TracksCrossing,
        Kind::HoleClearance,
        Kind::CopperEdgeClearance,
    ];
    let mut board = board.clone();
    let poured = ecad_fill::refill(board.clone());
    board.edit("Fill zones", |e| poured.store(e)).unwrap();
    board.zones.retain(|z| z.teardrop.is_none());
    let found = ecad_drc::check(board, true).findings;
    let is_fill = |f: &ecad_drc::Finding<Kind>| f.items.iter().any(|i| i.name.contains("one"));
    let those = |kinds: &[Kind]| {
        let found = found.iter().filter(|f| kinds.contains(&f.kind) && !is_fill(f));
        let tell = |f: &ecad_drc::Finding<Kind>| {
            let items: Vec<&str> = f.items.iter().map(|i| &*i.name).collect();
            let (x, y) = (f64::from(f.at.x) / MM, f64::from(f.at.y) / MM);
            format!("{} {} at {x:.3},{y:.3}", f.message, items.join(" / "))
        };
        found.map(tell).collect()
    };
    [those(&close), those(&[Kind::UnconnectedItems]), those(&[Kind::TrackDangling])]
}

fn cross(a: Vec2, b: Vec2) -> f64 {
    a.x * b.y - a.y * b.x
}

/// How much of two parallel tracks lies side by side, and how far apart they are.
fn beside(a: &Track, b: &Track) -> Option<(f64, f64)> {
    let v = a.end.vec() - a.start.vec();
    let w = b.end.vec() - b.start.vec();
    let long = v.length();
    if a.layer != b.layer || long < 1.0 || cross(v, w).abs() > 1e-3 * long * w.length() {
        return None;
    }
    let place = |p: Pt| (p.vec() - a.start.vec()).dot(v) / long;
    let (c, d) = (place(b.start), place(b.end));
    let shared = c.max(d).min(long) - c.min(d).max(0.0);
    let apart = cross(v, b.start.vec() - a.start.vec()).abs() / long;
    (shared > 0.0).then_some((shared, apart))
}

fn tracks_of(router: &Router) -> Vec<Track> {
    let copper = router.head().into_iter();
    copper.filter_map(|c| if let Copper::Track(t) = c { Some(t) } else { None }).collect()
}

/// How much of the tracks runs beside another one at the given distance, of how much.
fn coupled(tracks: &[Track], apart: f64) -> [f64; 2] {
    let Some(first) = tracks.first().map(|t| t.net) else { return [0.0; 2] };
    let own = tracks.iter().filter(|t| t.net == first && t.mid.is_none());
    let mut sum = [0.0; 2];
    for a in own {
        sum[1] += a.start.distance(a.end);
        for b in tracks.iter().filter(|t| t.net != first && t.mid.is_none()) {
            if let Some((shared, d)) = beside(a, b)
                && (d - apart).abs() < 2000.0
            {
                sum[0] += shared;
            }
        }
    }
    sum
}

#[derive(Default)]
struct Sums {
    drags: usize,
    there: usize,
    steps: usize,
    steps_there: usize,
    before: [f64; 2],
    after: [f64; 2],
    worse: [usize; 3],
    times: Vec<Duration>,
    /// How far the dragged track is from the pointer after each move.
    off: Vec<f64>,
}

/// `ROUTE_BOARDS` is a list of files. `ROUTE_GROUPS=5` drags up to five tracks side by side
/// instead of pairs, `ROUTE_DRAGS` tells how many drags per board, `ROUTE_AROUND` turns pushing
/// off, and `ROUTE_CHECK` runs the design checks after each. `ROUTE_SINGLE` drags one line of
/// each pair, as KiCad does. `ROUTE_SHOW` lists the drags, and `ROUTE_ONLY="X Y"` with
/// `ROUTE_FAR=MM` repeats one of them.
#[test]
#[ignore = "needs boards"]
fn drags_what_belongs_together() {
    let files = std::env::var("ROUTE_BOARDS").expect("ROUTE_BOARDS lists boards");
    let number =
        |name: &str, or: usize| std::env::var(name).map_or(or, |v| v.parse().expect("a number"));
    let (group, drags) = (number("ROUTE_GROUPS", 1), number("ROUTE_DRAGS", 30));
    let checks = std::env::var_os("ROUTE_CHECK").is_some();
    let is_around = std::env::var_os("ROUTE_AROUND").is_some();
    let mode = if is_around { Mode::WalkAround } else { Mode::Shove };
    let mut all = Sums::default();
    for file in files.lines().filter(|l| !l.is_empty()) {
        let board = Board::open(std::path::Path::new(file)).unwrap();
        let rules = Rules::load(&board, &Places::new(&board));
        let places = Places::with_rules(&board, &rules);
        let mut dice = Dice(0x2545_f491_4f6c_dd1d);
        let long = |t: &Track| t.start.distance(t.end) / MM;
        let good = board.tracks.iter().enumerate();
        let good = good.filter(|(_, t)| t.mid.is_none() && long(t) > 0.5 && !t.locked);
        let good: Vec<usize> = good.map(|(i, _)| i).collect();
        let before = if checks { faults(&board) } else { Default::default() };
        let mut sums = Sums::default();
        // Most tracks belong to no pair, and are left out right away.
        for _ in 0..drags * 40 {
            let only = std::env::var("ROUTE_ONLY").unwrap_or_default();
            if sums.drags == drags || good.is_empty() {
                break;
            }
            let place =
                |i: usize| format!("{} {}", board.tracks[i].start.x, board.tracks[i].start.y);
            let picked = good.iter().copied().find(|&i| place(i) == only);
            let i = picked.unwrap_or(good[dice.below(good.len())]);
            let track = &board.tracks[i];
            let settings = Settings { mode, ..Settings::default() };
            let mut router = Router::new(rules.on(&board, &places), settings);
            let v = track.end.vec() - track.start.vec();
            let middle = (track.start.vec() + v.scaled(0.5)).round();
            let spot = |router: &Router, i: usize| {
                let shown = LayerSet::ALL_COPPER;
                let layer = Layer::F_CU;
                let pointer =
                    Pointer { at: middle, reach: 0, grid: None, snaps: true, layer, shown };
                router.spot_on(Place::Track(i as u32), &pointer)
            };
            let Some(start) = spot(&router, i) else { continue };
            let others = board.tracks.iter().enumerate().filter(|(j, _)| *j != i);
            let near = others.filter_map(|(j, t)| {
                let (shared, apart) = beside(track, t)?;
                (shared > 0.3 * MM && apart > 1000.0 && apart < 0.8 * group as f64 * MM)
                    .then_some((apart as i64, j))
            });
            let mut near: Vec<_> = near.collect();
            near.sort_unstable();
            if group > 1 {
                near.truncate(group - 1);
                let ids = near.iter().filter_map(|&(_, j)| spot(&router, j)?.item);
                let ids: Vec<_> = ids.collect();
                if ids.is_empty() || !router.start_drag_with(start, &ids, false) {
                    continue;
                }
            } else if !router.start_drag(start, false) || router.nets().len() < 2 {
                continue;
            }
            if std::env::var_os("ROUTE_SINGLE").is_some() {
                router.settings.drag_pairs = false;
                router.start_drag(start, false);
            }
            let from = start.at;
            router.go_to(Spot::from(from));
            let old = tracks_of(&router);
            let partner = |t: &&Track| t.net != track.net;
            let apart = old.iter().filter(partner).filter_map(|t| beside(track, t));
            let apart = apart.map(|b| b.1).min_by(f64::total_cmp).unwrap_or(0.0);
            sums.drags += 1;
            let far = dice.between(0.2, 2.0) * if dice.below(2) == 0 { -1.0 } else { 1.0 };
            let far = std::env::var("ROUTE_FAR").map_or(far, |f| f.parse().unwrap());
            let across = Vec2::new(-v.y, v.x).scaled(far * MM / v.length());
            let steps = (far.abs() / 0.05).ceil() as usize;
            let mut is_there = false;
            // Within so much of the pointer. A track may slip onto a line with its neighbour.
            let near = 0.1 + f64::from(track.width) / MM;
            for step in 1..=steps {
                let by = across.scaled(step as f64 / steps as f64).round();
                let clock = Instant::now();
                router.go_to(Spot::from(from + pt(by.x, by.y)));
                sums.times.push(clock.elapsed());
                let own = tracks_of(&router).into_iter().filter(|t| t.net == track.net);
                let to = from + pt(by.x, by.y);
                let off = own.map(|t| ecad_poly::Segment { a: t.start, b: t.end }.distance_to(to));
                let off = off.min().map_or(f64::INFINITY, |d| f64::from(d) / MM);
                is_there = off <= near;
                sums.off.push(off);
                sums.steps += 1;
                sums.steps_there += usize::from(is_there);
            }
            sums.there += usize::from(is_there);
            let new = tracks_of(&router);
            let (b, a) = (coupled(&old, apart), coupled(&new, apart));
            for k in 0..2 {
                sums.before[k] += b[k];
                sums.after[k] += a[k];
            }
            let name = |t: &Track| board.nets[t.net.0 as usize].clone();
            let what = format!(
                "{} [{}] at {:.3},{:.3} on {} by {far:.2}",
                name(track),
                place(i),
                f64::from(from.x) / MM,
                f64::from(from.y) / MM,
                track.layer.name()
            );
            if std::env::var_os("ROUTE_SHOW").is_some() {
                println!("  {what}: there {is_there}, coupled {:.2?} then {:.2?}", b, a);
            }
            let is_ok = router.is_ok();
            let Some(changes) = router.finish(false) else {
                if !is_ok {
                    println!("  {what}: not possible from the start");
                }
                continue;
            };
            if checks {
                let mut after = board.clone();
                after.edit("Drag", |e| changes.apply(e)).unwrap();
                let after = faults(&after);
                for k in 0..3 {
                    if after[k].len() <= before[k].len() {
                        continue;
                    }
                    sums.worse[k] += 1;
                    println!("  {what}: {} faults, then {}", before[k].len(), after[k].len());
                    for new in after[k].iter().filter(|f| !before[k].contains(f)) {
                        println!("    {new}");
                    }
                }
            }
        }
        println!("{file}: {}", sums.line());
        all.add(sums);
    }
    println!("all: {}", all.line());
    all.times.sort_unstable();
    let part = |part: usize| all.times[(all.times.len() - 1) * part / 100];
    all.off.retain(|d| d.is_finite());
    all.off.sort_unstable_by(f64::total_cmp);
    let far = |part: usize| all.off[(all.off.len() - 1) * part / 100];
    println!(
        "off the pointer: {:.3} mm on average, half {:.3}, 90% {:.3}",
        all.off.iter().sum::<f64>() / all.off.len() as f64,
        far(50),
        far(90)
    );
    println!(
        "one move: half {:.1?}, 90% {:.1?}, 99% {:.1?}, {:.1?}",
        part(50),
        part(90),
        part(99),
        part(100)
    );
}

impl Sums {
    fn line(&self) -> String {
        let part = |[a, b]: [f64; 2]| 100.0 * a / b.max(1.0);
        format!(
            "{} of {} drags got there, {} of {} moves; coupled {:.1}% before, {:.1}% after; {:?} \
             with new faults (too close, open, loose)",
            self.there,
            self.drags,
            self.steps_there,
            self.steps,
            part(self.before),
            part(self.after),
            self.worse
        )
    }

    fn add(&mut self, other: Sums) {
        self.drags += other.drags;
        self.there += other.there;
        self.steps += other.steps;
        self.steps_there += other.steps_there;
        for k in 0..2 {
            self.before[k] += other.before[k];
            self.after[k] += other.after[k];
        }
        for k in 0..3 {
            self.worse[k] += other.worse[k];
        }
        self.times.extend(other.times);
        self.off.extend(other.off);
    }
}
