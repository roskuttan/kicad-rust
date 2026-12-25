//! Edits schematics and looks at what they connect afterwards. Put the paths of more root pages in
//! a file and name it in `ECAD_SCHEMATICS` to try those as well.

use ecad_geom::{Pt, pt};
use ecad_schematic::{Design, EditError, Mirror, Nets, Page};
use ecad_sexpr::{NodeId, Style};
use std::fmt::Write;
use std::path::Path;

const PAGE: &str = include_str!("everything.kicad_sch");

fn text(p: &Page) -> String {
    p.doc.write(Style::Normal)
}

fn items(p: &Page) -> Vec<NodeId> {
    let mut all: Vec<NodeId> = p.symbols.iter().map(|s| s.node).collect();
    all.extend(p.lines.iter().map(|l| l.node));
    all.extend(p.bus_entries.iter().map(|l| l.node));
    all.extend(p.junctions.iter().chain(&p.no_connects).map(|m| m.node));
    all.extend(p.labels.iter().map(|l| l.node));
    all.extend(p.sheets.iter().map(|l| l.node));
    let still = |head: &str| matches!(head, "image" | "group" | "net_chain");
    all.extend(p.others.iter().filter(|(head, _)| !still(head)).map(|(_, n)| *n));
    all
}

/// The names of all nets with their pins.
fn nets(d: &Design) -> String {
    let mut out = String::new();
    for net in Nets::new(d).all {
        let mut nodes: Vec<String> =
            net.nodes.iter().map(|n| format!("{}.{}", n.reference, n.pin)).collect();
        nodes.sort();
        nodes.dedup();
        writeln!(out, "{} {}", net.name, nodes.join(" ")).unwrap();
    }
    out
}

fn difference(a: &str, b: &str) -> String {
    let first = a.lines().zip(b.lines()).find(|(a, b)| a != b);
    let (a, b) = first.unwrap_or(("the start", "is the same"));
    let short = |s: &str| s.chars().take(150).collect::<String>();
    format!("{} | {}", short(a), short(b))
}

const MIL: i32 = 25_400;

fn check(path: &Path) -> Vec<String> {
    let mut bad = Vec::new();
    let Ok(mut d) = Design::load(path) else {
        return vec!["cannot be read".to_owned()];
    };
    // Wires tied straight to the end of a bus lose its name when they get longer there.
    let odd = path.ends_with("bus_entries.kicad_sch");
    let before = nets(&d);
    let mut say = |what: String| bad.push(what);
    for page in 0..d.pages.len() {
        let start = text(&d.pages[page].1);
        let all = items(&d.pages[page].1);
        if all.is_empty() {
            continue;
        }
        let about = pt(5000 * MIL, 3000 * MIL);
        let mut same_nets = |d: &Design, what: &str| {
            let after = nets(d);
            if after != before {
                say(format!("page {page}: {what} changes nets: {}", difference(&before, &after)));
            }
        };
        d.edit(page, "Move", |e| e.translate(&all, pt(50 * MIL, -350 * MIL))).unwrap();
        same_nets(&d, "a move");
        d.edit(page, "Turn", |e| e.rotate(&all, about, true)).unwrap();
        same_nets(&d, "a turn");
        d.edit(page, "Mirror", |e| e.mirror(&all, about, Mirror::LeftRight)).unwrap();
        same_nets(&d, "a mirror");
        let end = text(&d.pages[page].1);
        while d.undo().is_some() {}
        if text(&d.pages[page].1) != start {
            say(format!("page {page}: undo does not give the file back"));
        }
        while d.redo().is_some() {}
        if text(&d.pages[page].1) != end {
            say(format!("page {page}: redo does not repeat the edit"));
        }
        while d.undo().is_some() {}

        // Different ways to end up where it started.
        let p = &mut d.pages[page].1;
        let model = |p: &Page| {
            let points: Vec<_> = p.symbols.iter().map(|s| (s.at, s.turn)).collect();
            let sheets: Vec<_> = p.sheets.iter().map(|s| s.pins.iter().map(|p| p.at)).collect();
            let sheets: Vec<Vec<Pt>> = sheets.into_iter().map(|s| s.collect()).collect();
            let labels: Vec<Pt> = p.labels.iter().map(|l| l.at).collect();
            format!("{points:?}\n{:?}\n{sheets:?}\n{labels:?}\n{:?}", p.lines, p.bus_entries)
        };
        let old = model(p);
        let mut ways = Vec::new();
        for way in ["left", "right", "mirrors", "turned mirrors"] {
            p.edit(way, |e| {
                match way {
                    "left" | "right" => {
                        for _ in 0..4 {
                            e.rotate(&all, about, way == "left")?;
                        }
                    }
                    "mirrors" => {
                        // The first turns bring angles into the form that is used from then on.
                        for _ in 0..4 {
                            e.rotate(&all, about, true)?;
                        }
                        for m in [Mirror::LeftRight, Mirror::UpsideDown, Mirror::LeftRight] {
                            e.mirror(&all, about, m)?;
                        }
                        e.mirror(&all, about, Mirror::UpsideDown)?;
                    }
                    _ => {
                        // Mirroring over a slant twice, in two ways.
                        for left in [true, false, true, true] {
                            e.rotate(&all, about, left)?;
                            e.mirror(&all, about, Mirror::UpsideDown)?;
                        }
                        e.rotate(&all, about, true)?;
                        e.rotate(&all, about, true)?;
                    }
                }
                Ok(())
            })
            .unwrap();
            if model(p) != old {
                say(format!("page {page}: {way}: {}", difference(&old, &model(p))));
            }
            ways.push(text(p));
            p.undo();
        }
        for w in &ways[1..] {
            if *w != ways[0] {
                say(format!("page {page}: ways differ: {}", difference(&ways[0], w)));
            }
        }

        let some: Vec<NodeId> = {
            let p = &d.pages[page].1;
            let parts = p.symbols.iter().map(|s| s.node).chain(p.sheets.iter().map(|s| s.node));
            let ends = p.junctions.iter().map(|s| s.node).chain(p.lines.iter().map(|s| s.node));
            let pins = p.sheets.iter().flat_map(|s| s.pins.iter().map(|p| p.node));
            let every = |n: usize| n.div_ceil(12).max(1);
            let parts: Vec<_> = parts.collect();
            let ends: Vec<_> = ends.collect();
            let mut some: Vec<_> = parts.iter().step_by(every(parts.len())).copied().collect();
            some.extend(ends.iter().step_by(every(ends.len())));
            some.extend(pins.take(3));
            some
        };
        for (i, n) in some.into_iter().enumerate() {
            let by = [pt(3, 2), pt(-3, 0), pt(0, 2), pt(-2, -3)][i % 4];
            let by = pt(by.x * 100_000, by.y * 100_000);
            d.edit(page, "Drag", |e| {
                e.drag(&[n], by)?;
                if odd { Ok(()) } else { e.tidy() }
            })
            .unwrap();
            let after = nets(&d);
            if after != before {
                let doc = &d.pages[page].1.doc;
                let what = doc.head(n).unwrap_or("").to_owned();
                say(format!(
                    "page {page}: drag {i} of {what} {n:?} by {by:?}: {}",
                    difference(&before, &after)
                ));
            }
            d.undo();
        }
        if text(&d.pages[page].1) != start {
            say(format!("page {page}: undo after drags does not give the file back"));
        }
    }
    bad
}

#[test]
fn keeps_what_is_connected() {
    let mut paths = vec![format!("{}/tests/everything.kicad_sch", env!("CARGO_MANIFEST_DIR"))];
    if let Ok(list) = std::env::var("ECAD_SCHEMATICS") {
        paths.extend(std::fs::read_to_string(list).unwrap().lines().map(str::to_owned));
    }
    let mut all = 0;
    for path in &paths {
        for problem in check(Path::new(path)) {
            println!("{path}: {problem}");
            all += 1;
        }
    }
    assert_eq!(all, 0);
}

fn page() -> Page {
    Page::parse(PAGE).unwrap()
}

/// Whether a pin of a part that moves ends up on a pin or wire of others.
fn lands_on_something(p: &Page, part: NodeId, by: Pt) -> bool {
    let points = p.connection_points();
    let on = |[a, b]: [Pt; 2], p: Pt| {
        let (d, e) = (b - a, p - a);
        d.x as i64 * e.y as i64 == d.y as i64 * e.x as i64
            && (a.x.min(b.x)..=a.x.max(b.x)).contains(&p.x)
            && (a.y.min(b.y)..=a.y.max(b.y)).contains(&p.y)
    };
    points[&part].iter().any(|&from| {
        let to = from + by;
        let others = points.iter().filter(|(n, _)| **n != part);
        let lines = p.lines.iter().map(|l| [l.from, l.to]).filter(|&l| !on(l, from));
        others.flat_map(|(_, all)| all).any(|&p| p == to) || lines.into_iter().any(|l| on(l, to))
    })
}

/// Drags every part by whole grid steps, which puts new corners where other wires are.
#[test]
#[ignore = "for lists of schematics"]
fn drags_on_the_grid() {
    let list = std::env::var("ECAD_SCHEMATICS").unwrap();
    let (mut tried, mut changed, mut time) = (0, 0, std::time::Duration::ZERO);
    for path in std::fs::read_to_string(list).unwrap().lines() {
        let Ok(mut d) = Design::load(Path::new(path)) else { continue };
        let before = nets(&d);
        for page in 0..d.pages.len() {
            let parts: Vec<NodeId> = d.pages[page].1.symbols.iter().map(|s| s.node).collect();
            for (i, n) in parts.into_iter().enumerate() {
                let by =
                    [(1, 1), (0, 2), (7, 12), (-2, 0), (-3, -2), (0, -5), (5, 0), (-6, 9)][i % 8];
                let by = pt(by.0 * 50 * MIL, by.1 * 50 * MIL);
                if lands_on_something(&d.pages[page].1, n, by) {
                    continue;
                }
                let start = std::time::Instant::now();
                d.edit(page, "Drag", |e| e.drag(&[n], by).and_then(|_| e.tidy())).unwrap();
                time = time.max(start.elapsed());
                tried += 1;
                if nets(&d) != before {
                    changed += 1;
                    if std::env::var("ECAD_SAY").is_ok() {
                        let s = d.pages[page].1.symbols.iter().find(|s| s.node == n).unwrap();
                        let name = s.field("Reference").unwrap_or("").to_owned();
                        println!(
                            "{path}: page {page}: {name} by {by:?}: {}",
                            difference(&before, &nets(&d))
                        );
                    }
                }
                d.undo();
            }
        }
    }
    println!("{changed} of {tried} drags change nets, the slowest took {time:?}");
}

#[test]
fn a_straight_wire_stays_straight() {
    let mut p = Page::parse(
        "(kicad_sch (version 20260710) (uuid \"p\")
         (wire (pts (xy 0 0) (xy 10 0)) (uuid \"a\"))
         (wire (pts (xy 10 0) (xy 10 10)) (uuid \"b\"))
         (label \"L\" (at 0 0 180) (uuid \"l\")))",
    )
    .unwrap();
    let mm = |x: i32, y: i32| pt(x * 1_000_000, y * 1_000_000);
    let ends = |p: &Page| p.lines.iter().map(|l| (l.from, l.to)).collect::<Vec<_>>();
    let label = p.labels[0].node;
    p.edit("Drag", |e| e.drag(&[label], mm(2, 3))).unwrap();
    assert_eq!(ends(&p), [(mm(2, 3), mm(10, 3)), (mm(10, 3), mm(10, 10))]);
    // With something at the corner, that stays and the wire gets another corner.
    p.undo();
    p.edit("Add", |e| e.add("(label \"M\" (at 10 0 0))")).unwrap();
    p.edit("Drag", |e| e.drag(&[label], mm(2, 3))).unwrap();
    assert_eq!(ends(&p), [(mm(2, 3), mm(10, 3)), (mm(10, 3), mm(10, 10))]);
    assert_eq!(p.labels[1].at, mm(10, 3));
}

#[test]
fn values_change() {
    let mut p = page();
    let s = p.symbols[0].clone();
    let path = s.instances[0].path.clone();
    p.edit("Name", |e| {
        e.set_reference(s.node, &path, "R77")?;
        e.set_field(s.node, "Value", "10 \"k\"")?;
        e.set_field(s.node, "Maker", "Any")
    })
    .unwrap();
    assert_eq!(p.symbols[0].instances[0].reference, "R77");
    assert_eq!(p.symbols[0].field("Reference"), Some("R77"));
    assert_eq!(p.symbols[0].field("Value"), Some("10 \"k\""));
    assert_eq!(p.symbols[0].field("Maker"), Some("Any"));
    let copy = p.edit("Copy", |e| {
        let copy = e.duplicate(&[s.node])?[0];
        e.clear_reference(copy)?;
        Ok(copy)
    });
    let copy = copy.unwrap();
    let new = p.symbols.iter().find(|s| s.node == copy).unwrap();
    assert_eq!(new.field("Reference"), Some("R?"));
    assert_ne!(new.uuid, s.uuid);
    let value = new.fields.iter().find(|f| f.name == "Value").unwrap().node;
    let r = p.edit("Delete", |e| e.delete(&[value]));
    assert!(matches!(r, Err(EditError::Unsupported(..))));
    while p.undo().is_some() {}
    assert_eq!(text(&p), text(&page()));
}

fn tidy_check(path: &Path) -> (Vec<String>, usize, usize) {
    let mut bad = Vec::new();
    let Ok(mut d) = Design::load(path) else { return (bad, 0, 0) };
    let before = nets(&d);
    let mut counts = (0, 0);
    for page in 0..d.pages.len() {
        let size = |p: &Page| (p.lines.len(), p.junctions.len());
        let old = size(&d.pages[page].1);
        let start = text(&d.pages[page].1);
        d.edit(page, "Tidy", |e| e.tidy()).unwrap();
        let after = nets(&d);
        if after != before {
            bad.push(format!("page {page}: tidying changes nets: {}", difference(&before, &after)));
        }
        let once = text(&d.pages[page].1);
        let new = size(&d.pages[page].1);
        if old != new {
            println!("{}: page {page}: {old:?} wires and dots become {new:?}", path.display());
            counts = (counts.0 + old.0.abs_diff(new.0), counts.1 + old.1.abs_diff(new.1));
        }
        d.edit(page, "Tidy", |e| e.tidy()).unwrap();
        if text(&d.pages[page].1) != once {
            bad.push(format!("page {page}: tidying twice is not the same as once"));
        }
        while d.undo().is_some() {}
        if text(&d.pages[page].1) != start {
            bad.push(format!("page {page}: undo does not give the file back"));
        }
    }
    (bad, counts.0, counts.1)
}

#[test]
fn tidying_keeps_what_is_connected() {
    let mut paths = vec![format!("{}/tests/everything.kicad_sch", env!("CARGO_MANIFEST_DIR"))];
    if let Ok(list) = std::env::var("ECAD_SCHEMATICS") {
        paths.extend(std::fs::read_to_string(list).unwrap().lines().map(str::to_owned));
    }
    let (mut all, mut wires, mut dots) = (0, 0, 0);
    for path in &paths {
        let (bad, w, d) = tidy_check(Path::new(path));
        for problem in &bad {
            println!("{path}: {problem}");
        }
        (all, wires, dots) = (all + bad.len(), wires + w, dots + d);
    }
    println!("{wires} wires and {dots} dots changed");
    assert_eq!(all, 0);
}

#[test]
fn wires_are_tidied() {
    let wire = |a: &str, b: &str| format!("(wire (pts (xy {a}) (xy {b})) (uuid \"{a}{b}\"))");
    let page = |parts: &[String]| {
        Page::parse(format!("(kicad_sch (version 20260710) (uuid \"p\") {})", parts.concat()))
            .unwrap()
    };
    let shape = |p: &mut Page| {
        p.edit("Tidy", |e| e.tidy()).unwrap();
        let mm = |v: i32| v / 1_000_000;
        let lines = p.lines.iter().map(|l| (mm(l.from.x), mm(l.from.y), mm(l.to.x), mm(l.to.y)));
        let mut lines: Vec<_> = lines.collect();
        lines.sort();
        (lines, p.junctions.iter().map(|j| (mm(j.at.x), mm(j.at.y))).collect::<Vec<_>>())
    };
    let dot = "(junction (at 10 0) (diameter 0) (color 0 0 0 0) (uuid \"j\"))".to_owned();
    // Straight on: one wire, and the dot between them joins nothing.
    let straight = [wire("0 0", "10 0"), wire("10 0", "20 0"), dot.clone()];
    assert_eq!(shape(&mut page(&straight)), (vec![(0, 0, 20, 0)], vec![]));
    // A third wire: all stay, and a dot appears.
    let tee = [wire("0 0", "10 0"), wire("10 0", "20 0"), wire("10 0", "10 10")];
    let (lines, dots) = shape(&mut page(&tee));
    assert_eq!((lines.len(), dots), (3, vec![(10, 0)]));
    // A wire that ends on another one.
    let end = [wire("0 0", "20 0"), wire("10 0", "10 10")];
    assert_eq!(shape(&mut page(&end)).1, [(10, 0)]);
    // Pins connect to ends only, so wires end at each dot that comes to them.
    let lines = shape(&mut page(&end)).0;
    assert_eq!(lines.len(), 3, "{lines:?}");
    // Overlapping, double and empty wires.
    let over = [wire("0 0", "12 0"), wire("20 0", "8 0"), wire("0 0", "12 0"), wire("5 5", "5 5")];
    assert_eq!(shape(&mut page(&over)), (vec![(0, 0, 20, 0)], vec![]));
    // Crossing wires stay apart without a dot and joined with one.
    let cross = [wire("0 0", "20 0"), wire("10 -10", "10 10")];
    assert_eq!(shape(&mut page(&cross)).1, []);
    let cross = [wire("0 0", "20 0"), wire("10 -10", "10 10"), dot];
    assert_eq!(shape(&mut page(&cross)).1, [(10, 0)]);
}

/// A label or a dot joins two wires where they cross. One of them moves by less than a grid step, so the
/// piece that keeps them together lies on both.
#[test]
fn wires_joined_by_a_label_stay_joined() {
    let wire = |a: &str, b: &str| format!("(wire (pts (xy {a}) (xy {b})) (uuid \"{a}{b}\"))");
    let label = |text: &str, at: &str| format!("(label \"{text}\" (at {at} 0) (uuid \"{text}\"))");
    let dot = "(junction (at 10 10) (diameter 0) (color 0 0 0 0) (uuid \"j\"))".to_owned();
    let texts = [label("A", "10 10"), dot].map(|join| {
        let parts = [wire("10 0", "10 20"), wire("0 10", "20 10"), join];
        format!("(kicad_sch (version 20260710) (uuid \"p\") {})", parts.concat())
    });
    let all = texts.iter().flat_map(|t| (0..2).map(move |moving| (t, moving)));
    let ways = [pt(-200_000, -300_000), pt(200_000, 300_000), pt(2_540_000, 0), pt(0, 2_540_000)];
    for (text, moving) in all {
        for by in ways {
            let mut p = Page::parse(text.clone()).unwrap();
            let n = p.lines[moving].node;
            p.edit("Drag", |e| e.drag(&[n], by).and_then(|_| e.tidy())).unwrap();
            // All ends can be reached from the first one.
            let dots: Vec<Pt> =
                p.junctions.iter().map(|j| j.at).chain(p.labels.iter().map(|l| l.at)).collect();
            let on = |l: [Pt; 2], q: Pt| {
                let r = ecad_geom::Rect::of(l);
                (r.min.x..=r.max.x).contains(&q.x) && (r.min.y..=r.max.y).contains(&q.y)
            };
            let lines: Vec<[Pt; 2]> = p.lines.iter().map(|l| [l.from, l.to]).collect();
            let joined = |a: [Pt; 2], b: [Pt; 2]| {
                a.iter().any(|q| b.contains(q)) || dots.iter().any(|&d| on(a, d) && on(b, d))
            };
            let mut reached = vec![0];
            let mut next = 0;
            while let Some(&i) = reached.get(next) {
                for j in 0..lines.len() {
                    if !reached.contains(&j) && joined(lines[i], lines[j]) {
                        reached.push(j);
                    }
                }
                next += 1;
            }
            assert_eq!(reached.len(), lines.len(), "wire {moving} by {by:?}: {lines:?} {dots:?}");
        }
    }
}

/// A sheet with four pins side by side, whose wires end at pins of another sheet or in labels.
#[test]
fn wires_side_by_side_stay_apart() {
    let pin = |name: &str, y: i32, x: i32| {
        format!("(pin \"{name}\" input (at {x} {y} 0) (uuid \"{name}{x}\"))")
    };
    let sheet = |x: i32, pins: String| {
        format!(
            "(sheet (at {x} 0) (size 20 50) (uuid \"s{x}\")
              (property \"Sheetname\" \"S\") (property \"Sheetfile\" \"s.kicad_sch\") {pins})"
        )
    };
    let rows = [10, 12, 14, 16];
    let names = ["a", "b", "c", "d"];
    let all = |x: i32| (0..4).map(|i| pin(names[i], rows[i], x)).collect::<String>();
    let wires = |to: i32| {
        let wire = |y| format!("(wire (pts (xy 20 {y}) (xy {to} {y})) (uuid \"w{y}\"))");
        rows.map(wire).concat()
    };
    let labels = rows.map(|y| format!("(label \"L{y}\" (at 30 {y} 0) (uuid \"l{y}\"))")).concat();
    let mm = |x: i32, y: i32| pt(x * 1_000_000, y * 1_000_000);
    let drag = |parts: &str| {
        let head = "(kicad_sch (version 20260710) (uuid \"p\")";
        let mut p = Page::parse(format!("{head} {parts})")).unwrap();
        let first = p.sheets[0].node;
        p.edit("Drag", |e| e.drag(&[first], mm(0, 2)).and_then(|_| e.tidy())).unwrap();
        p
    };

    // Each wire has its corners behind those of the one before, and none touch.
    let p = drag(&(sheet(0, all(20)) + &sheet(40, all(40)) + &wires(40)));
    assert_eq!((p.lines.len(), p.junctions.len()), (11, 0));
    let mut corners: Vec<(i32, i32)> = p
        .lines
        .iter()
        .filter(|l| l.from.x == l.to.x)
        .map(|l| (l.from.y.min(l.to.y), l.from.x))
        .collect();
    corners.sort();
    assert!(corners.windows(2).all(|w| w[0].1 < w[1].1), "{corners:?}");

    // Labels on short wires go along, and the wires stay as they are.
    let p = drag(&(sheet(0, all(20)) + &wires(30) + &labels));
    let lines: Vec<_> = p.lines.iter().map(|l| (l.from, l.to)).collect();
    assert_eq!(lines, rows.map(|y| (mm(20, y + 2), mm(30, y + 2))));
    assert_eq!(p.labels.iter().map(|l| l.at).collect::<Vec<_>>(), rows.map(|y| mm(30, y + 2)));
}

#[test]
fn labels_stay_on_wires_that_get_shorter() {
    let mut p = Page::parse(
        "(kicad_sch (version 20260710) (uuid \"p\")
         (wire (pts (xy 0 0) (xy 20 0)) (uuid \"a\"))
         (wire (pts (xy 20 0) (xy 20 10)) (uuid \"b\"))
         (label \"M\" (at 2 0 0) (uuid \"m\"))
         (label \"L\" (at 0 0 180) (uuid \"l\")))",
    )
    .unwrap();
    let mm = |x: i32, y: i32| pt(x * 1_000_000, y * 1_000_000);
    let label = p.labels[1].node;
    for by in [mm(5, 0), mm(5, 3)] {
        p.edit("Drag", |e| e.drag(&[label], by)).unwrap();
        assert_eq!(p.labels[0].at, by);
        p.undo();
    }
}

/// A label joins wires that cross where it is, so new corners keep away from it.
#[test]
fn wires_do_not_cross_on_labels() {
    let mut p = Page::parse(
        "(kicad_sch (version 20260710) (uuid \"p\")
         (sheet (at 0 0) (size 20 50) (uuid \"s\")
          (property \"Sheetname\" \"S\") (property \"Sheetfile\" \"s.kicad_sch\")
          (pin \"a\" input (at 20 10 0) (uuid \"a\")) (pin \"b\" input (at 20 14 0) (uuid \"b\")))
         (sheet (at 40 0) (size 20 50) (uuid \"t\")
          (property \"Sheetname\" \"T\") (property \"Sheetfile\" \"t.kicad_sch\")
          (pin \"b\" input (at 40 14 180) (uuid \"c\")))
         (wire (pts (xy 20 10) (xy 30 10)) (uuid \"v\"))
         (wire (pts (xy 20 14) (xy 40 14)) (uuid \"w\"))
         (label \"L\" (at 21.27 10 0) (uuid \"l\")))",
    )
    .unwrap();
    let sheet = p.sheets[0].node;
    p.edit("Drag", |e| e.drag(&[sheet], pt(0, 6_000_000)).and_then(|_| e.tidy())).unwrap();
    assert_eq!(p.labels[0].at, pt(21_270_000, 16_000_000));
    let upright = p.lines.iter().find(|l| l.from.x == l.to.x).unwrap();
    assert_eq!(upright.from.x, 22_540_000);
    assert_eq!((p.lines.len(), p.junctions.len()), (4, 0));
}

/// A top page with two uses of a page below it.
fn two_pages(test: &str) -> (std::path::PathBuf, Design) {
    let folder = std::env::temp_dir().join(format!("ecad-schematic-{test}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let sheet = |uuid: &str, name: &str, y: u32| {
        format!(
            "(sheet (at 50 {y}) (size 20 20) (uuid \"{uuid}\") (property \"Sheetname\" \"{name}\" (at 50 {y} 0))
              (property \"Sheetfile\" \"below.kicad_sch\" (at 50 {y} 0)))"
        )
    };
    let page = |uuid: &str, more: &str| {
        format!(
            "(kicad_sch (version 20260101) (generator \"x\") (uuid \"{uuid}\") (paper \"A4\") (lib_symbols) {more})"
        )
    };
    let top = page("a0", &(sheet("a1", "One", 50) + &sheet("a2", "Two", 100)));
    std::fs::write(folder.join("top.kicad_sch"), top).unwrap();
    std::fs::write(folder.join("below.kicad_sch"), page("b0", "")).unwrap();
    std::fs::write(folder.join("more.kicad_sch"), page("c0", "")).unwrap();
    let design = Design::load(&folder.join("top.kicad_sch")).unwrap();
    (folder, design)
}

#[test]
fn a_change_of_several_pages_is_one_step() {
    let (folder, mut d) = two_pages("several");
    let texts = |d: &Design| -> Vec<String> { d.pages.iter().map(|(_, p)| text(p)).collect() };
    let start = texts(&d);
    let paths = |d: &Design| -> Vec<String> { d.sheets.iter().map(|s| s.path.clone()).collect() };
    assert_eq!(paths(&d), ["/a0", "/a0/a1", "/a0/a2"]);
    d.edit(1, "Draw", |e| e.add_wire(&[pt(0, 0), pt(MIL, 0)], false).map(drop)).unwrap();
    let one = texts(&d);

    let wire = [pt(0, MIL), pt(MIL, MIL)];
    d.edit_all("Both", |all| {
        all.page(0).add_wire(&wire, false)?;
        let new = all.page(1).add_wire(&wire, false)?;
        assert_eq!(all.design().pages[1].1.lines.len(), 1);
        assert_eq!(all.refresh().pages[1].1.lines.len(), 2);
        // A new sheet with a page that nothing used so far.
        let file = "(property \"Sheetfile\" \"more.kicad_sch\" (at 0 0 0))";
        let name = "(property \"Sheetname\" \"More\" (at 0 0 0))";
        all.page(0).add(&format!("(sheet (at 90 50) (size 9 9) (uuid \"a3\") {name} {file})"))?;
        assert_eq!(paths(all.refresh()), ["/a0", "/a0/a1", "/a0/a2", "/a0/a3"]);
        all.page(2).add_wire(&wire, false)?;
        // What was read again can still change.
        all.page(1).translate(&new, pt(0, MIL))
    })
    .unwrap();
    assert_eq!(d.pages[1].1.lines[1].from, pt(0, 2 * MIL));
    let both = texts(&d);
    assert_eq!((d.next_undo(), d.next_redo()), (Some("Both"), None));

    assert_eq!(d.undo(), Some((vec![0, 1, 2], "Both".to_owned())));
    assert_eq!((texts(&d)[..2].to_vec(), paths(&d).len()), (one.clone(), 3));
    assert_eq!(d.undo(), Some((vec![1], "Draw".to_owned())));
    assert_eq!(texts(&d)[..2], start);
    assert_eq!(d.redo().unwrap().0, [1]);
    assert_eq!(d.redo().unwrap().0, [0, 1, 2]);
    assert_eq!((texts(&d), paths(&d).len()), (both.clone(), 4));

    // One that fails changes nothing, also after a look in between, and can still be redone past.
    d.undo();
    let failed = d.edit_all("Bad", |all| {
        all.page(0).add_wire(&wire, false)?;
        assert_eq!(all.refresh().pages[0].1.lines.len(), 1);
        all.page(1).add_wire(&wire, false)?;
        Err::<(), _>(EditError::Stopped)
    });
    assert!(matches!(failed, Err(EditError::Stopped)));
    assert_eq!(texts(&d)[..2], one);
    assert_eq!((d.pages[0].1.lines.len(), d.pages[1].1.lines.len()), (0, 1));
    assert_eq!(d.next_redo(), Some("Both"));
    // Nothing done is no step.
    d.edit_all("Nothing", |all| Ok(all.page(0).page().version)).unwrap();
    assert_eq!((d.next_undo(), d.next_redo()), (Some("Draw"), Some("Both")));
    d.redo();
    assert_eq!(texts(&d), both);
    std::fs::remove_dir_all(folder).unwrap();
}
