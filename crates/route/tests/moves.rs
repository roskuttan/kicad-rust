//! Moves parts about on real boards and looks at what happens to the tracks.

use ecad_board::{Board, Edit};
use ecad_drc::Kind;
use ecad_geom::{Angle, Pt, pt};
use ecad_route::{Copper, Mode, Place, Pose, Router, Settings};
use ecad_rules::Rules;
use ecad_shape::Places;
use std::collections::HashSet;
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
}

const CLOSE: [Kind; 5] = [
    Kind::Clearance,
    Kind::ShortingItems,
    Kind::TracksCrossing,
    Kind::HoleClearance,
    Kind::CopperEdgeClearance,
];

/// What is wrong on a board: things too close, not connected, and loose ends. Areas are filled
/// again, and only count for what is connected.
fn faults(board: &Board) -> [Vec<String>; 3] {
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
    [those(&CLOSE), those(&[Kind::UnconnectedItems]), those(&[Kind::TrackDangling, Kind::ViaDangling])]
}

/// Takes up what is too close now and lets the autorouter join everything.
fn finish(old: &Board, board: &mut Board) {
    let clock = Instant::now();
    let close = |b: &Board| {
        let found = ecad_drc::check(b.clone(), true).findings;
        found.into_iter().filter(|f| CLOSE.contains(&f.kind)).collect::<Vec<_>>()
    };
    let before: Vec<String> = close(old).into_iter().map(|f| f.message).collect();
    let mut bad = std::collections::HashSet::new();
    for f in close(board).iter().filter(|f| !before.contains(&f.message)) {
        bad.extend(f.items.iter().map(|i| i.node));
    }
    let tracks = board.tracks.iter().filter(|t| !t.locked).map(|t| t.node);
    let vias = board.vias.iter().filter(|v| !v.locked).map(|v| v.node);
    let gone: Vec<_> = tracks.chain(vias).filter(|n| bad.contains(n)).collect();
    board.edit("Take up", |e| e.delete(&gone)).unwrap();
    let look = clock.elapsed();
    let clock = Instant::now();
    let rules = Rules::load(board, &Places::new(board));
    let compute = ecad_compute::Compute::new(ecad_compute::Choice { cores: None });
    let watch = ecad_compute::Watch::default();
    let out = ecad_autoroute::route(board, &rules, &compute, &watch);
    println!("    took up {}, wanted {}, open {}, {look:.1?} and {:.1?}", gone.len(), out.wanted, out.open.len(), clock.elapsed());
    out.copper.add_to(board).unwrap();
}

/// A fault without what changes when a track gets longer.
fn gist(fault: &str) -> String {
    let fault = fault.split(" at ").next().unwrap_or(fault);
    let is_word = |w: &&str| !w.starts_with(|c: char| c.is_ascii_digit()) && *w != "/";
    let mut words: Vec<&str> = fault.split_whitespace().filter(is_word).collect();
    words.sort_unstable();
    words.join(" ")
}

/// Whether the part itself has room there, when no tracks are on the board.
fn has_room(board: &Board, part: usize, pose: &Pose) -> bool {
    let mut bare = board.clone();
    bare.tracks.clear();
    bare.vias.clear();
    bare.zones.clear();
    let node = bare.footprints[part].node;
    let bad = |board: Board| -> Vec<String> {
        let found = ecad_drc::check(board, true).findings;
        let bad = |f: &&ecad_drc::Finding<Kind>| {
            CLOSE.contains(&f.kind)
                || matches!(f.kind, Kind::CourtyardsOverlap | Kind::CopperOutsideBoard)
        };
        let tell = |f: &ecad_drc::Finding<Kind>| {
            let items: Vec<&str> = f.items.iter().map(|i| &*i.name).collect();
            format!("{:?} {}", f.kind, items.join(" / "))
        };
        found.iter().filter(bad).map(tell).collect()
    };
    let before = bad(bare);
    let mut after = board.clone();
    after.edit("Move", |e| put(e, node, pose)).unwrap();
    after.tracks.clear();
    after.vias.clear();
    after.zones.clear();
    bad(after).iter().all(|b| before.contains(b))
}

fn put(e: &mut Edit, node: ecad_sexpr::NodeId, pose: &Pose) -> Result<(), ecad_board::EditError> {
    if pose.is_flipped {
        e.flip(&[node], pose.about)?;
    }
    if pose.turn != Angle::ZERO {
        e.rotate(&[node], pose.about, pose.turn)?;
    }
    e.translate(&[node], pose.by)
}

fn number(name: &str, or: usize) -> usize {
    std::env::var(name).map_or(or, |v| v.parse().expect("a number"))
}

/// `ROUTE_BOARDS` is a list of files. `ROUTE_MOVES` tells how many moves per board, `ROUTE_FAR` how
/// far at most in tenths of a millimetre, `ROUTE_TURN` turns every part by 90 degrees too,
/// `ROUTE_FLIP` puts it on the other side, `ROUTE_AROUND` turns pushing off, `ROUTE_TALK` lists the
/// faults, `ROUTE_ONLY=n` repeats one move, and `ROUTE_SAVE=dir` saves the boards before and
/// after.
#[test]
#[ignore = "needs boards"]
fn parts_take_their_tracks_along() {
    let files = std::env::var("ROUTE_BOARDS").expect("ROUTE_BOARDS lists boards");
    let (moves, far) = (number("ROUTE_MOVES", 20), number("ROUTE_FAR", 20));
    let is_set = |name: &str| std::env::var_os(name).is_some();
    let only = std::env::var("ROUTE_ONLY").ok().map(|v| v.parse::<usize>().expect("a number"));
    let mode = if is_set("ROUTE_AROUND") { Mode::WalkAround } else { Mode::Shove };
    let patience = Duration::from_millis(number("ROUTE_PATIENCE", 500) as u64);
    let mut times: Vec<Duration> = Vec::new();
    let mut all = [0usize; 8];
    for file in files.lines().filter(|l| !l.is_empty()) {
        let board = Board::open(std::path::Path::new(file)).unwrap();
        let rules = Rules::load(&board, &Places::new(&board));
        let places = Places::with_rules(&board, &rules);
        let before = faults(&board);
        let mut dice = Dice(0x2545_f491_4f6c_dd1d);
        let mut sums = [0usize; 8];
        let settings = Settings { mode, ..Settings::default() };
        let mut router = Router::new(rules.on(&board, &places), settings);
        for _ in 0..moves * 10 {
            if sums[0] == moves || board.footprints.is_empty() {
                break;
            }
            let part = dice.below(board.footprints.len());
            let f = &board.footprints[part];
            let mut some = || (dice.below(2 * far + 1) as i32 - far as i32) * 100_000;
            let by = pt(some(), some());
            let turn = Angle(if is_set("ROUTE_TURN") { 90.0 } else { 0.0 });
            let pose = Pose { about: f.transform.translate, is_flipped: is_set("ROUTE_FLIP"), turn, by };
            let is_joined = |p: Pt| board.tracks.iter().any(|t| t.start == p || t.end == p);
            let joined = f.pads.iter().filter(|p| is_joined(p.position)).count();
            if f.locked || joined == 0 || pose.is_start() || !has_room(&board, part, &pose) {
                continue;
            }
            sums[0] += 1;
            if only.is_some_and(|n| n != sums[0]) {
                continue;
            }
            router.start_carry(&[part as u32], &[]);
            let clock = Instant::now();
            router.carry_to(&pose, patience);
            let time = clock.elapsed();
            times.push(time);
            let open = router.open_ends();
            let clashes = router.clashes().len();
            let changes = router.changes();
            router.cancel();
            let pushed = changes.moved.iter().filter(|(_, c)| {
                let net = match c {
                    Copper::Track(t) => t.net,
                    Copper::Via(v) => v.net,
                };
                !f.pads.iter().any(|p| p.net == net)
            });
            let pushed = pushed.count();
            if std::env::var_os("SHOW").is_some() { for p in &changes.removed { if let Place::Track(i) = p { let t = &board.tracks[*i as usize]; println!("REMOVED {:?} {:?} net {:?}", t.start, t.end, t.net); } } for (p, c) in &changes.moved { if let (Place::Track(i), Copper::Track(n)) = (p, c) { let t = &board.tracks[*i as usize]; println!("MOVED {:?} {:?} net {:?} -> {:?} {:?}", t.start, t.end, t.net, n.start, n.end); } } }
            let mut new = board.clone();
            let node = f.node;
            new.edit("Move", |e| {
                changes.apply(e)?;
                put(e, node, &pose)
            })
            .unwrap();
            if is_set("ROUTE_FINISH") {
                finish(&board, &mut new);
            }
            let after = faults(&new);
            let known: Vec<HashSet<String>> =
                before.iter().map(|all| all.iter().map(|f| gist(f)).collect()).collect();
            let is_new = |k: usize, f: &String| !known[k].contains(&gist(f));
            let worse: Vec<bool> = (0..3)
                .map(|k| match k {
                    0 => after[k].iter().any(|f| is_new(k, f)),
                    _ => after[k].len() > before[k].len(),
                })
                .collect();
            for k in 0..3 {
                sums[2 + k] += usize::from(worse[k]);
            }
            sums[1] += usize::from(!worse[0] && !worse[1]);
            sums[5] += usize::from(open + clashes > 0);
            sums[7] += usize::from(open + clashes == 0 && (worse[0] || worse[1]));
            sums[6] += usize::from(pushed > 0);
            if is_set("ROUTE_TALK") && worse.iter().any(|w| *w) {
                let (x, y) = (f64::from(by.x) / MM, f64::from(by.y) / MM);
                println!(
                    "  {}: {} ({} pads, {joined} with tracks) by {x},{y}: {open} open, {clashes} clash, {pushed} \
                     pushed, {time:.1?}",
                    sums[0],
                    f.reference(),
                    f.pads.len()
                );
                for k in 0..3 {
                    after[k].iter().filter(|f| is_new(k, f)).take(6).for_each(|f| println!("    {f}"));
                }
            }
            if let Ok(dir) = std::env::var("ROUTE_SAVE") {
                let name = std::path::Path::new(file).file_stem().unwrap().to_string_lossy();
                let to = |what: &str| format!("{dir}/{name}-{}-{what}.kicad_pcb", sums[0]);
                std::fs::write(to("before"), board.doc.write(Default::default())).unwrap();
                std::fs::write(to("after"), new.doc.write(Default::default())).unwrap();
            }
        }
        println!("{file}: {}", told(&sums));
        for (a, s) in all.iter_mut().zip(sums) {
            *a += s;
        }
    }
    println!("all: {}", told(&all));
    times.sort_unstable();
    if let Some(last) = times.len().checked_sub(1) {
        let part = |part: usize| times[last * part / 100];
        println!("half {:.1?}, 90% {:.1?}, slowest {:.1?}", part(50), part(90), part(100));
    }
}

fn told(sums: &[usize; 8]) -> String {
    let [all, good, close, open, loose, given_up, pushed, silent] = sums;
    format!(
        "{good} of {all} moves are fine; new: {close} too close, {open} open, {loose} loose; \
         {given_up} with tracks given up, {pushed} pushed others, {silent} wrong and not told"
    )
}
