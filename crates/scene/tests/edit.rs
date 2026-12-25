//! Edits a board and checks that what is drawn moved the same way.
//!
//! Set `ECAD_BOARDS` to a file with one board per line to try real boards too.

use ecad_board::{Board, Fill, Layer, Shape, Text};
use ecad_geom::{Angle, MM, Pt, Vec2, pt};
use ecad_scene::{Scene, Source, Surface, build};
use ecad_sexpr::{NodeId, Style};
use std::collections::BTreeMap;
use std::fmt::Write;

/// Area, its first moments and its bounds: enough to tell where a shape is, however it was cut
/// into triangles.
#[derive(Clone, Copy, Default, Debug)]
struct Weight {
    area: f64,
    x: f64,
    y: f64,
    /// Around the origin of the measure.
    spread: f64,
}

impl Weight {
    fn add(&mut self, area: f64, c: Vec2, own: f64) {
        self.area += area;
        self.x += area * c.x;
        self.y += area * c.y;
        self.spread += area * (c.x * c.x + c.y * c.y) + own;
    }
    fn center(&self) -> Vec2 {
        Vec2::new(self.x / self.area, self.y / self.area)
    }
    /// Mean distance from the centre.
    fn size(&self) -> f64 {
        let c = self.center();
        (self.spread / self.area - c.x * c.x - c.y * c.y).max(0.0).sqrt()
    }
}

type Weights = BTreeMap<String, (Source, Surface, Weight)>;

fn weights(board: &Board, scene: &Scene) -> Weights {
    let mut out = Weights::new();
    for sheet in &scene.sheets {
        let mut add = |item: u32, area: f64, c: Vec2, own: f64| {
            let source = scene.items[item as usize].source;
            let key = format!("{:?} {:?}", node(board, source), sheet.surface);
            let entry = out.entry(key).or_insert((source, sheet.surface, Weight::default()));
            entry.2.add(area, c, own);
        };
        for b in &sheet.bars {
            let (l, w) =
                (2.0 * (b.along[0] as f64).hypot(b.along[1] as f64), 2.0 * b.across as f64);
            let c = pt(b.center[0], b.center[1]).vec();
            add(b.item, l * w, c, l * w * (l * l + w * w) / 12.0);
        }
        for t in sheet.indices.chunks(3) {
            let v = [t[0], t[1], t[2]].map(|i| sheet.vertices[i as usize]);
            let p = v.map(|v| pt(v.at[0], v.at[1]).vec());
            let area = (p[1] - p[0]).cross(p[2] - p[0]).abs() / 2.0;
            let c = Vec2::new((p[0].x + p[1].x + p[2].x) / 3.0, (p[0].y + p[1].y + p[2].y) / 3.0);
            let sides = p.iter().map(|&q| (q - c).dot(q - c)).sum::<f64>();
            add(v[0].item, area, c, area * sides / 12.0);
        }
    }
    out
}

fn node(b: &Board, s: Source) -> NodeId {
    let i = |i: u32| i as usize;
    match s {
        Source::Track(n) => b.tracks[i(n)].node,
        Source::Via(n) => b.vias[i(n)].node,
        Source::Zone(n) => b.zones[i(n)].node,
        Source::Shape(n) => b.shapes[i(n)].node,
        Source::Text(n) => b.texts[i(n)].node,
        Source::TextBox(n) => b.text_boxes[i(n)].text.node,
        Source::Table(n) => b.tables[i(n)].node,
        Source::Dimension(n) => b.dimensions[i(n)].node,
        Source::Target(n) => b.targets[i(n)].node,
        Source::Barcode(n) => b.barcodes[i(n)].text.node,
        Source::Pad { footprint, pad } => b.footprints[i(footprint)].pads[i(pad)].node,
        Source::FootprintShape { footprint, shape } => {
            b.footprints[i(footprint)].shapes[i(shape)].node
        }
        Source::FootprintText { footprint, text } => b.footprints[i(footprint)].texts[i(text)].node,
        Source::FootprintZone { footprint, zone } => b.footprints[i(footprint)].zones[i(zone)].node,
        Source::FootprintTextBox { footprint, text_box } => {
            b.footprints[i(footprint)].text_boxes[i(text_box)].text.node
        }
        Source::FootprintTable { footprint, table } => {
            b.footprints[i(footprint)].tables[i(table)].node
        }
        Source::FootprintDimension { footprint, dimension } => {
            b.footprints[i(footprint)].dimensions[i(dimension)].node
        }
        Source::FootprintBarcode { footprint, barcode } => {
            b.footprints[i(footprint)].barcodes[i(barcode)].text.node
        }
        Source::Node(_) | Source::Pin { .. } | Source::Frame(_) => unreachable!("not on boards"),
    }
}

fn hatched(s: &Shape) -> bool {
    !matches!(s.fill, Fill::None | Fill::Solid)
}

/// How far a shape may be from where it should be, and how much its area may differ.
fn slack(b: &Board, s: Source, w: &Weight, turned: bool) -> (f64, f64) {
    let mm = MM as f64;
    let exact = (2000.0, 0.004);
    // Text that is not mirrored on the other side starts from another corner.
    let both_sides = |t: &Text| !t.layer.is_copper() && b.opposite(t.layer) == t.layer;
    match s {
        Source::TextBox(n) if both_sides(&b.text_boxes[n as usize].text) => (3.0 * mm, 0.01),
        // Outlines count the border's width at quarter turns only, and rectangles become outlines.
        Source::TextBox(_) | Source::FootprintTextBox { .. } if turned => (0.15 * mm, 0.03),
        Source::Text(n) if both_sides(&b.texts[n as usize]) => (w.size() * 8.0 + mm, 0.01),
        // These measure along an axis of the board.
        Source::Dimension(_) | Source::FootprintDimension { .. } if turned => (f64::MAX, f64::MAX),
        // These keep upright, so they may turn by half around their anchor. Dimensions place
        // their text again.
        Source::FootprintText { footprint, text } => {
            let t = &b.footprints[footprint as usize].texts[text as usize];
            if t.keep_upright || both_sides(t) { (w.size() * 8.0 + mm, 0.01) } else { exact }
        }
        Source::Dimension(_) | Source::FootprintDimension { .. } => (5.0 * mm, 0.2),
        Source::Shape(n) if hatched(&b.shapes[n as usize]) => (mm, 0.2),
        Source::FootprintShape { footprint, shape }
            if hatched(&b.footprints[footprint as usize].shapes[shape as usize]) =>
        {
            (mm, 0.2)
        }
        Source::Table(n) if both_sides(&b.tables[n as usize].cells[0].content.text) => {
            (10.0 * mm, 0.01)
        }
        Source::Barcode(n) if both_sides(&b.barcodes[n as usize].text) => (0.2 * mm, 0.01),
        // Short pieces of arcs overlap in other places.
        Source::Shape(_) | Source::FootprintShape { .. } | Source::Track(_) if turned => {
            (0.02 * mm, 0.25)
        }
        _ => exact,
    }
}

fn items(b: &Board) -> Vec<NodeId> {
    let settings = [
        "version",
        "generator",
        "generator_version",
        "host",
        "general",
        "paper",
        "page",
        "layers",
        "title_block",
        "property",
        "setup",
        "net",
        "image",
    ];
    let doc = &b.doc;
    doc.args(doc.root()).filter(|&n| doc.head(n).is_some_and(|h| !settings.contains(&h))).collect()
}

/// The board as text that does not depend on where nodes are.
fn shape_of(b: &Board) -> String {
    let mut out = String::new();
    let mut add = |x: &dyn std::fmt::Debug| writeln!(out, "{x:?}").unwrap();
    b.footprints.iter().for_each(|x| add(x));
    b.tracks.iter().for_each(|x| add(x));
    b.vias.iter().for_each(|x| add(x));
    b.zones.iter().for_each(|x| add(x));
    b.shapes.iter().for_each(|x| add(x));
    b.texts.iter().for_each(|x| add(x));
    b.text_boxes.iter().for_each(|x| add(x));
    b.tables.iter().for_each(|x| add(x));
    b.dimensions.iter().for_each(|x| add(x));
    b.barcodes.iter().for_each(|x| add(x));
    b.targets.iter().for_each(|x| add(x));
    let mut clean = String::with_capacity(out.len());
    let mut rest = out.as_str();
    while let Some(i) = rest.find('(') {
        let (before, after) = (&rest[..i], &rest[i + 1..]);
        rest = after;
        if let Some(before) = before.strip_suffix("NodeId") {
            clean.push_str(before);
            rest = &after[after.find(')').unwrap()..];
        } else if let Some(before) = before.strip_suffix("Angle") {
            // Files write the same angle in different ways.
            let end = after.find(')').unwrap();
            let angle = Angle(after[..end].parse().unwrap()).normalized();
            write!(clean, "{before}{:.4}", angle.0).unwrap();
            rest = &after[end..];
        } else {
            clean.push_str(before);
        }
    }
    clean + rest
}

fn first_difference(a: &str, b: &str) -> Option<String> {
    let i =
        a.bytes().zip(b.bytes()).position(|(x, y)| x != y).or((a.len() != b.len()).then_some(0))?;
    let cut = |s: &str| {
        String::from_utf8_lossy(&s.as_bytes()[i.saturating_sub(150)..(i + 60).min(s.len())])
            .into_owned()
    };
    Some(format!("\n  {}\n  {}", cut(a), cut(b)))
}

struct Move {
    name: &'static str,
    run: fn(&mut Board, &[NodeId], Pt),
    /// Where a point goes, relative to the centre.
    map: fn(Vec2) -> Vec2,
    flips: bool,
    /// How many times gives the start again.
    order: usize,
}

const MOVES: &[Move] = &[
    Move {
        name: "translate",
        run: |b, n, _| b.edit("Move", |e| e.translate(n, pt(1_234_567, -7_654_321))).unwrap(),
        map: |p| Vec2::new(p.x + 1_234_567.0, p.y - 7_654_321.0),
        flips: false,
        order: 0,
    },
    Move {
        name: "quarter",
        run: |b, n, c| b.edit("Turn", |e| e.rotate(n, c, Angle(90.0))).unwrap(),
        map: |p| p.rotated(Angle(90.0)),
        flips: false,
        order: 4,
    },
    Move {
        name: "turn",
        run: |b, n, c| b.edit("Turn", |e| e.rotate(n, c, Angle(37.5))).unwrap(),
        map: |p| p.rotated(Angle(37.5)),
        flips: false,
        order: 0,
    },
    Move {
        name: "flip",
        run: |b, n, c| b.edit("Flip", |e| e.flip(n, c)).unwrap(),
        map: |p| Vec2::new(-p.x, p.y),
        flips: true,
        order: 2,
    },
    Move {
        name: "flip upright",
        run: |b, n, c| b.edit("Flip", |e| e.flip_upright(n, c)).unwrap(),
        map: |p| Vec2::new(p.x, -p.y),
        flips: true,
        order: 2,
    },
];

fn check(name: &str, text: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let Ok(mut b) = Board::parse(text) else {
        return problems;
    };
    let written = b.doc.write(Style::Normal);
    let start = shape_of(&b);
    let scene = build(&b);
    let before = weights(&b, &scene);
    let center = scene.bounds;
    let center = pt((center.min.x / 2) + center.max.x / 2, center.min.y / 2 + center.max.y / 2);
    let nodes = items(&b);
    for m in MOVES {
        let mut say = |what: String| problems.push(format!("{name}: {}: {what}", m.name));
        (m.run)(&mut b, &nodes, center);

        // What the edit left in the lists is what a reader sees.
        let again = Board::parse(b.doc.write(Style::Normal)).unwrap();
        if let Some(d) = first_difference(&shape_of(&b), &shape_of(&again)) {
            say(format!("the lists differ from the file:{d}"));
        }

        let after = weights(&b, &build(&b));
        let mut lines = 0;
        for (source, surface, w) in before.values() {
            if w.area < 1e6 {
                continue;
            }
            let surface = match surface {
                Surface::Layer(l) if m.flips => Surface::Layer(b.opposite(*l)),
                s => *s,
            };
            let key = format!("{:?} {surface:?}", node(&b, *source));
            let (by, area) = slack(&b, *source, w, m.name == "turn");
            let goal = (m.map)(w.center() - center.vec()) + center.vec();
            let wrong = match after.get(&key) {
                // Not every board has both layers of a pair.
                None if !m.flips => Some("is gone".to_owned()),
                None => {
                    let there = |l| b.layers.iter().any(|d| d.layer == l);
                    matches!(surface, Surface::Layer(l) if there(l)).then(|| "is gone".to_owned())
                }
                Some((_, _, a)) => {
                    let off = (a.center() - goal).length();
                    let grown = (a.area / w.area - 1.0).abs();
                    let spread = (a.size() - w.size()).abs();
                    (off > by || grown > area || spread > by.max(w.size() * 0.02)).then(|| {
                        format!("is off by {off:.0} nm, area {grown:.4}, size {spread:.0}")
                    })
                }
            };
            if let Some(wrong) = wrong {
                lines += 1;
                if lines <= 4 {
                    let head = b.doc.head(node(&b, *source)).unwrap_or("");
                    say(format!("{source:?} ({head}) on {surface:?} {wrong}"));
                }
            }
        }
        if lines > 4 {
            say(format!("and {} more", lines - 4));
        }

        if m.order > 0 {
            for _ in 1..m.order {
                (m.run)(&mut b, &nodes, center);
            }
            if let Some(d) = first_difference(&start, &shape_of(&b)) {
                say(format!("{} times is not the start:{d}", m.order));
            }
        }
        let moved = b.doc.write(Style::Normal);
        let mut count = 0;
        while b.undo().is_some() {
            count += 1;
        }
        if b.doc.write(Style::Normal) != written || shape_of(&b) != start {
            say("undo does not give the start".into());
        }
        for _ in 0..count {
            b.redo();
        }
        if b.doc.write(Style::Normal) != moved {
            say("redo does not give the change".into());
        }
        while b.undo().is_some() {}
    }
    problems
}

#[test]
fn moves_what_is_drawn() {
    let mut problems = check("everything", include_str!("everything.kicad_pcb"));
    if let Ok(list) = std::env::var("ECAD_BOARDS") {
        for path in std::fs::read_to_string(list).unwrap().lines() {
            let Ok(text) = std::fs::read_to_string(path) else {
                continue;
            };
            for p in check(path, &text) {
                println!("{p}");
                problems.push(p);
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn sides_have_opposites() {
    let b = Board::parse(include_str!("everything.kicad_pcb")).unwrap();
    let opposite = |a: &str| b.opposite(Layer::from_name(a).unwrap()).name();
    assert_eq!(opposite("F.Cu"), "B.Cu");
    assert_eq!(opposite("In1.Cu"), "In2.Cu");
    assert_eq!(opposite("B.SilkS"), "F.SilkS");
    assert_eq!(opposite("Edge.Cuts"), "Edge.Cuts");
    assert_eq!(opposite("User.1"), "User.2");
}

#[test]
fn what_is_remembered_does_not_change_the_picture() {
    let zone = |shift: i32| {
        let points: String = (0..400)
            .map(|i| {
                let a = i as f64 / 400.0 * std::f64::consts::TAU;
                let r = if i % 2 == 0 { 9.0 } else { 7.0 };
                format!("(xy {:.4} {:.4})", 20.0 + shift as f64 + r * a.cos(), 20.0 + r * a.sin())
            })
            .collect();
        format!(
            "(zone (net \"A\") (layer \"F.Cu\") (uuid \"z{shift}\") (polygon (pts {points}))
              (filled_polygon (layer \"F.Cu\") (pts {points})))"
        )
    };
    let text = format!(
        "(kicad_pcb (version 20260710) (generator \"x\") (layers (0 \"F.Cu\" signal)) {}{})",
        zone(0),
        zone(30)
    );
    let mut b = Board::parse(text).unwrap();
    let mut memory = ecad_scene::Memory::default();
    let show = |s: ecad_scene::Scene| format!("{:?}", (s.sheets, s.items, s.bounds));
    for _ in 0..3 {
        let again = ecad_scene::build_again(&b, &mut memory);
        assert!(again.counts().triangles > 700);
        assert_eq!(show(again), show(ecad_scene::build(&b)));
        let first = b.zones[0].node;
        b.edit("Move", |e| e.translate(&[first], ecad_geom::pt(1_000_000, 0))).unwrap();
    }
}
