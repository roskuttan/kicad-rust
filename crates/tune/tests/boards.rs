//! Tunes whole boards whose shapes were taken off.

use ecad_board::Board;
use ecad_drc::Kind;
use ecad_tune::{Ask, Options, Want, tune};
use std::path::Path;
use std::time::Instant;

/// Things that are too close, that are not connected, loose ends, and wrong lengths.
fn faults(board: &Board) -> [Vec<String>; 4] {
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
    [
        those(&close),
        those(&[Kind::UnconnectedItems]),
        those(&[Kind::TrackDangling]),
        those(&[Kind::LengthOutOfRange, Kind::SkewOutOfRange]),
    ]
}

/// `TUNE_BOARDS` is a list of files. Takes all shapes off and lays new ones by the rules, or with
/// `TUNE_SOME` only where a length is wrong. With
/// `TUNE_CHECK` the design checks look at the boards before and after. `TUNE_SHOW` lists all connections, `TUNE_OUT` is a folder for the results.
#[test]
#[ignore = "needs boards"]
fn tunes_whole_boards() {
    let files = std::env::var("TUNE_BOARDS").expect("TUNE_BOARDS lists boards");
    let has = |name: &str| std::env::var_os(name).is_some();
    for file in files.lines().filter(|l| !l.is_empty()) {
        let original = Board::open(Path::new(file)).unwrap();
        let mut board = original.clone();
        let options = Options { again: !has("TUNE_SOME"), ..Options::default() };
        let clock = Instant::now();
        let done = tune(&mut board, &Ask::Rules, &options).unwrap();
        let time = clock.elapsed();
        let mm = |x: i64| x as f64 / 1e6;
        let state = |w: &Want, length: i64| match length {
            _ if w.is_open => "open",
            l if l < w.least => "too short",
            l if l > w.most => "too long",
            _ => "good",
        };
        let count = |f: &dyn Fn(&ecad_tune::Told) -> &'static str, what: &str| {
            done.all.iter().filter(|t| f(t) == what).count()
        };
        let states = ["good", "too short", "too long", "open"];
        let [before, after] = [
            &(|t: &ecad_tune::Told| state(&t.want, t.want.length)) as &dyn Fn(&_) -> &'static str,
            &|t: &ecad_tune::Told| state(&t.want, t.length),
        ]
        .map(|f| states.map(|s| format!("{} {s}", count(f, s))).join(", "));
        println!(
            "{file}: {} connections. Before: {before}. After: {after}. {} shapes taken off, {} new. {time:.1?}",
            done.all.len(),
            done.taken_off,
            done.shapes.len(),
        );
        for t in &done.all {
            if !has("TUNE_SHOW") && t.is_good() {
                continue;
            }
            let w = &t.want;
            let names: Vec<&str> = w.nets.iter().map(|n| &*board.nets[n.0 as usize]).collect();
            println!(
                "  {} ({}): {:.3} -> {:.3}, wanted {:.3} to {:.3}, best {:.3}, {} shapes, {}",
                names.join(" + "),
                w.why,
                mm(w.length),
                mm(t.length),
                mm(w.least),
                if w.most == i64::MAX { f64::INFINITY } else { mm(w.most) },
                mm(w.best),
                t.shapes,
                state(w, t.length),
            );
        }
        if has("TUNE_CHECK") {
            let (old, new) = (faults(&original), faults(&board));
            for (k, name) in ["too close", "open", "loose", "lengths"].iter().enumerate() {
                println!("  {name}: {} before, {} after", old[k].len(), new[k].len());
                let more = new[k].iter().filter(|f| !old[k].contains(f));
                more.take(12).for_each(|f| println!("    {f}"));
            }
        }
        if let Ok(folder) = std::env::var("TUNE_OUT") {
            let name = Path::new(file).file_name().unwrap();
            let text = board.doc.write(Default::default());
            std::fs::write(Path::new(&folder).join(name), text).unwrap();
        }
    }
}
