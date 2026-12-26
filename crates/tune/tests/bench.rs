//! Tunes one connection at a time.

use ecad_board::{Board, Layer, LayerSet, NetId};
use ecad_geom::{Pt, pt};
use ecad_route::{Place, Pointer};
use ecad_tune::{Aim, Bench, Goal, Known, Seen};
use std::path::Path;
use std::time::{Duration, Instant};

/// Two tracks of 30 and 24 mm, the second one with a corner, and a pair of 15 mm.
const BOARD: &str = r#"(kicad_pcb (version 20260710) (generator "x")
(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user) (5 "F.SilkS" user))
(footprint "P" (layer "F.Cu") (uuid "f1") (at 10 10)
  (pad "1" smd rect (at 0 0) (size 0.4 0.4) (layers "F.Cu") (net "D0") (uuid "a1"))
  (pad "2" smd rect (at 0 10) (size 0.4 0.4) (layers "F.Cu") (net "D1") (uuid "a2"))
  (pad "3" smd rect (at 0 24.8) (size 0.3 0.3) (layers "F.Cu") (net "X+") (uuid "a3"))
  (pad "4" smd rect (at 0 25.2) (size 0.3 0.3) (layers "F.Cu") (net "X-") (uuid "a4")))
(footprint "P" (layer "F.Cu") (uuid "f2") (at 40 10)
  (pad "1" smd rect (at 0 0) (size 0.4 0.4) (layers "F.Cu") (net "D0") (uuid "b1"))
  (pad "2" smd rect (at -10 14) (size 0.4 0.4) (layers "F.Cu") (net "D1") (uuid "b2"))
  (pad "3" smd rect (at -15 24.8) (size 0.3 0.3) (layers "F.Cu") (net "X+") (uuid "b3"))
  (pad "4" smd rect (at -15 25.2) (size 0.3 0.3) (layers "F.Cu") (net "X-") (uuid "b4")))
(segment (start 10 10) (end 40 10) (width 0.2) (layer "F.Cu") (net "D0") (uuid "t1"))
(segment (start 10 20) (end 30 20) (width 0.2) (layer "F.Cu") (net "D1") (uuid "t2"))
(segment (start 30 20) (end 30 24) (width 0.2) (layer "F.Cu") (net "D1") (uuid "t3"))
(segment (start 10 34.8) (end 25 34.8) (width 0.2) (layer "F.Cu") (net "X+") (uuid "t4"))
(segment (start 10 35.2) (end 25 35.2) (width 0.2) (layer "F.Cu") (net "X-") (uuid "t5")))"#;

fn mm(x: f64, y: f64) -> Pt {
    pt((x * 1e6) as i32, (y * 1e6) as i32)
}

fn pointer(at: Pt) -> Pointer {
    let shown = LayerSet::ALL_COPPER;
    Pointer { at, reach: 100_000, grid: None, snaps: true, layer: Layer::F_CU, shown }
}

/// What there is to see with the pointer at a place.
fn look(bench: &mut Bench, at: Pt, within: Option<[Pt; 2]>) -> Option<Seen> {
    let place = bench.at(&pointer(at))?;
    let track = matches!(place, Place::Track(_)).then_some(place);
    bench.look(place, &Aim { at, track, within })
}

/// The middle of what is new.
fn middle(seen: &Seen) -> f64 {
    let points = seen.found.iter().flat_map(|f| &f.shapes).flat_map(|s| &s.shaped.points);
    let all: Vec<i32> = points.flatten().map(|p| p.x).collect();
    f64::from(all.iter().min().unwrap() / 2 + all.iter().max().unwrap() / 2) / 1e6
}

#[test]
fn shapes_follow_the_pointer() {
    let mut board = Board::parse(BOARD).unwrap();
    let before = board.clone();
    let known = Known::of(&before);
    let places = known.places(&before);
    let mut bench = Bench::new(&before, &known, &places);

    // Nothing says how long it should be, but how long it is can be seen.
    let seen = look(&mut bench, mm(20.0, 10.0), None).unwrap();
    assert!(!seen.has_goal && seen.found.is_none());
    assert_eq!(seen.lines[0].1, 30_000_000);
    assert!(look(&mut bench, mm(20.0, 14.0), None).is_none());

    let net = |name: &str| NetId(before.nets.iter().position(|n| &**n == name).unwrap() as u32);
    bench.set_goal(Goal::Like(net("D0")));
    for x in [15.0, 20.0, 25.0] {
        let seen = look(&mut bench, mm(x, 20.0), None).unwrap();
        assert!(seen.has_goal && seen.lines[0].0.allows(seen.lines[0].1), "{:?}", seen.lines);
        assert!((middle(&seen) - x).abs() < 0.8, "{} at {x}", middle(&seen));
    }
    // Only where it is wanted, even if that is not enough.
    let stretch = Some([mm(26.5, 20.0), mm(29.0, 20.0)]);
    let seen = look(&mut bench, mm(26.5, 20.0), stretch).unwrap();
    assert!(seen.lines[0].0.allows(seen.lines[0].1));
    assert!((middle(&seen) - 27.75).abs() < 0.8, "{}", middle(&seen));
    bench.set_goal(Goal::Length(300_000_000));
    let seen = look(&mut bench, mm(26.5, 20.0), stretch).unwrap();
    let (want, length) = &seen.lines[0];
    assert!(want.length < *length && !want.allows(*length), "{length}");
    bench.set_goal(Goal::Like(net("D0")));
    // The short side has not enough room, so the shape goes where there is some.
    let seen = look(&mut bench, mm(30.0, 23.0), None).unwrap();
    assert!(seen.lines[0].0.allows(seen.lines[0].1));

    let found = seen.found.unwrap();
    assert_eq!(found.store(&mut board, "Match lengths", false).unwrap().len(), found.shapes.len());
    let known = Known::of(&board);
    let places = known.places(&board);
    let mut bench = Bench::new(&board, &known, &places);
    assert!((bench.length_of(net("D1")).unwrap() - 30_000_000).abs() < 10_000);
    bench.set_goal(Goal::Length(30_000_000));
    // It is right now, and knows its shape.
    let track = |t: &usize| Place::Track(*t as u32);
    let new = (0..board.tracks.len()).filter(|t| bench.shape_at(track(t)).is_some()).count();
    assert!(new > 4, "{new}");
    let seen = look(&mut bench, mm(10.5, 20.0), None).unwrap();
    assert!(seen.found.is_none() && seen.lines[0].0.is_good());
    assert_eq!(bench.shapes_on(&seen.lines[0].0).count(), found.shapes.len());
}

#[test]
fn a_pair_gets_longer_together() {
    let board = Board::parse(BOARD).unwrap();
    let known = Known::of(&board);
    let places = known.places(&board);
    let mut bench = Bench::new(&board, &known, &places);
    bench.set_goal(Goal::Length(20_000_000));
    let seen = look(&mut bench, mm(17.0, 35.2), None).unwrap();
    assert_eq!(seen.lines.len(), 2);
    assert!(seen.lines.iter().all(|(want, length)| want.allows(*length)), "{:?}", seen.lines);
    assert!((middle(&seen) - 17.0).abs() < 1.5, "{}", middle(&seen));
}

/// Beside a part, tracks may come closer to each other. That holds for a track that touches the area
/// there, but no longer for what is left of it behind a shape.
#[test]
fn what_is_left_of_a_track_can_need_more_room() {
    let dir = std::env::temp_dir().join(format!("ecad-tune-area-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let rule = "(version 1)\n(rule tight (condition \"A.intersectsArea('tight')\") \
                (constraint clearance (min 0.1mm)))\n";
    std::fs::write(dir.join("a.kicad_dru"), rule).unwrap();
    // The other track is 0.15 mm away, and 0.2 mm is what is needed elsewhere.
    let more = r#"
(segment (start 25 10.35) (end 30 10.35) (width 0.2) (layer "F.Cu") (net "N") (uuid "t6"))
(zone (net 0) (net_name "") (layer "F.Cu") (uuid "z1") (name "tight") (hatch edge 0.5)
  (keepout (tracks allowed) (vias allowed) (pads allowed) (copperpour allowed) (footprints allowed))
  (polygon (pts (xy 9 9) (xy 13 9) (xy 13 11) (xy 9 11)))))"#;
    let text = format!("{}{more}", BOARD.strip_suffix(')').unwrap());
    std::fs::write(dir.join("a.kicad_pcb"), text).unwrap();
    let mut board = Board::open(&dir.join("a.kicad_pcb")).unwrap();
    let close = |board: &Board| -> Vec<String> {
        let found = ecad_drc::check(board.clone(), true).findings.into_iter();
        let found = found.filter(|f| f.kind == ecad_drc::Kind::Clearance);
        let found = found.filter(|f| f.items.iter().any(|i| i.name.contains("[N]")));
        found.map(|f| f.message).collect()
    };
    assert_eq!(close(&board), Vec::<String>::new());

    let before = board.clone();
    let known = Known::of(&before);
    let places = known.places(&before);
    let mut bench = Bench::new(&before, &known, &places);
    bench.set_goal(Goal::Length(33_000_000));
    // Behind the other track there is room, and all before it still touches the area.
    let seen = look(&mut bench, mm(35.0, 10.0), None).unwrap();
    assert!(seen.lines[0].0.allows(seen.lines[0].1), "{:?}", seen.lines);
    for x in [35.0, 17.0] {
        let seen = look(&mut bench, mm(x, 10.0), None).unwrap();
        let Some(found) = seen.found else { continue };
        found.store(&mut board, "Match lengths", false).unwrap();
        assert_eq!(close(&board), Vec::<String>::new(), "at {x}");
        board = before.clone();
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// `TUNE_BOARDS` is a list of files. Takes all shapes off and points at each connection that is
/// too short then.
#[test]
#[ignore = "needs boards"]
fn points_at_all_that_is_short() {
    let files = std::env::var("TUNE_BOARDS").expect("TUNE_BOARDS lists boards");
    for file in files.lines().filter(|l| !l.is_empty()) {
        let mut board = Board::open(Path::new(file)).unwrap();
        let shapes = ecad_route::SavedShape::all(&board);
        board
            .edit("Take shapes off", |e| shapes.iter().try_for_each(|s| s.take_off(e).map(|_| ())))
            .unwrap();
        ecad_connect::settle_nets(&mut board);
        let clock = Instant::now();
        let known = Known::of(&board);
        let places = known.places(&board);
        let mut bench = Bench::new(&board, &known, &places);
        let ready = clock.elapsed();
        let wants = bench.wants().to_vec();
        let short = wants.iter().filter(|w| !w.is_open && w.length < w.least);
        let mut times: Vec<Duration> = Vec::new();
        let (mut enough, mut count) = (0, 0);
        for want in short {
            let own = board.tracks.iter().enumerate().filter(|(_, t)| want.items.contains(&t.node));
            let far = |t: &ecad_board::Track| t.start.distance_sq(t.end);
            let Some((i, t)) = own.max_by_key(|(_, t)| far(t)) else { continue };
            let at = pt(i32::midpoint(t.start.x, t.end.x), i32::midpoint(t.start.y, t.end.y));
            let clock = Instant::now();
            let track = Place::Track(i as u32);
            let seen = bench.look(track, &Aim { at, track: Some(track), within: None }).unwrap();
            times.push(clock.elapsed());
            count += 1;
            enough += usize::from(seen.lines.iter().all(|(w, length)| w.allows(*length)));
        }
        times.sort_unstable();
        let part = |p: usize| times.get(times.len().saturating_sub(1) * p / 100);
        println!(
            "{file}: ready in {ready:.2?}, {enough} of {count} get enough. Time: half {:.1?}, 90% \
             {:.1?}, {:.1?}",
            part(50),
            part(90),
            part(100)
        );
        let clock = Instant::now();
        bench.set_goal(Goal::Length(50_000_000));
        let i = board.tracks.iter().position(|t| t.net != NetId::NONE).unwrap();
        let place = Place::Track(i as u32);
        let at = board.tracks[i].start;
        let _ = bench.look(place, &Aim { at, track: Some(place), within: None });
        println!("  the first look with a length of one's own: {:.2?}", clock.elapsed());
    }
}
