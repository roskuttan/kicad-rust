//! Tests with things as they are in files, made by hand.

use super::layers::class;
use super::{convert, footprint};
use crate::allegro::blocks::{self, *};
use crate::allegro::file::{Chain, File, Role};
use ecad_geom::{Geometry, Pt};
use ecad_import::board::{Field, Layer, LayerSet, Mounting, PadKind, PadShape};

const NAMES: &[(Key, &str)] = &[
    (1, "GND"),
    (2, "+5V"),
    (3, "R1"),
    (4, "RES"),
    (5, "R0603"),
    (6, "PAD80X90"),
    (7, "1"),
    (8, "2"),
    (9, "VIA60"),
    (10, "ANODE"),
];

fn um(x: i32, y: i32) -> Pt {
    Pt { x: x * 1_000, y: y * 1_000 }
}

fn shape(kind: u8, x: i32, y: i32) -> Shape {
    Shape { kind, size: [x, y], ..Shape::default() }
}

fn stack(name: Key, drill: i32, layers: &[Shape], fixed: &[(usize, Shape)]) -> Block {
    let mut all = vec![Shape::default(); 21];
    fixed.iter().for_each(|(i, s)| all[*i] = *s);
    Block::Stack(Box::new(Stack {
        next: 0,
        name,
        start: 0,
        drill,
        slot: [0, 0],
        offset: [0, 0],
        plated: true,
        kind: None,
        array: (1, 1),
        fixed: all,
        layers: layers.iter().map(|s| [Shape::default(), Shape::default(), *s]).collect(),
    }))
}

fn field(next: Key, code: u16, value: Value) -> Block {
    Block::Field(blocks::Field { next, code, kind: 0, value })
}

fn text(next: Key, on: On, letters: Key, at: Point) -> Block {
    Block::Text(Text {
        next,
        on,
        size: 1,
        align: 1,
        mirrored: false,
        letters,
        group: 0,
        at,
        angle: 0,
    })
}

fn sizes() -> Block {
    let size = Letters { height: 1_000, width: 800, space: 1_000, line: 1_500, pen: 150 };
    Block::Definitions(0, Definitions::Letters(vec![size]))
}

fn smd() -> Block {
    stack(6, 0, &[shape(6, 800, 900)], &[(14, shape(6, 900, 1_000)), (16, shape(6, 800, 900))])
}

const COPPER: On = On { class: class::COPPER, sub: 0 };
const SILK: On = On { class: class::PACKAGE, sub: 0xf7 };
const SILK_NAME: On = On { class: class::REFERENCE, sub: 0xfb };

/// A resistor between two nets, with a track and a via.
fn board(back: bool) -> File {
    let pad = |next, net, assignment, pad, number| {
        let (next_in_net, pin, flags) = (net, 0, 0);
        Block::PlacedPad(PlacedPad { next, next_in_net, assignment, flags, pad, pin, number })
    };
    let at = |name, x| Block::Pad(Pad { name, at: [x, 0], stack: 50, flags: 0, angle: 0 });
    let line = |next, start, end| Block::Line(Line { next, width: 200, start, end });
    let names = ["TOP", "BOTTOM"].map(|n| LayerName { name: n.to_owned(), flags: 0 });
    let placed = Placed {
        next: 60,
        back,
        flags: 0,
        angle: 90_000,
        at: [5_000, 3_000],
        instance: 71,
        graphics: 62,
        pads: 40,
        texts: 64,
        others: 0,
        areas: 0,
    };
    let instance = Instance { next: 70, placed: 61, reference: 3, function: 0, fields: 0, pads: 0 };
    let resistor =
        Component { next: 0, device: 4, symbol: 0, first: 71, slot: 0, pins: 0, fields: 72 };
    let outline = On { class: class::BOARD, sub: 0xfd };
    let outline = Rect {
        next: 0,
        on: outline,
        filled: false,
        corners: [0, 0, 20_000, 10_000],
        fields: 0,
        angle: 0,
    };
    let round = shape(2, 600, 600);
    let blocks = vec![
        (20, Block::Net(Net { next: 21, name: 1, first: 30, fields: 0, group: 0 })),
        (21, Block::Net(Net { next: 0, name: 2, first: 31, fields: 0, group: 0 })),
        (30, Block::Assignment(Assignment { next: 20, net: 20, item: 40 })),
        (31, Block::Assignment(Assignment { next: 21, net: 21, item: 41 })),
        (40, pad(41, 32, 30, 44, 46)),
        (41, pad(61, 31, 31, 45, 0)),
        (44, at(7, -800)),
        (45, at(8, 800)),
        (46, Block::PinNumber(PinNumber { next: 0, number: 7, name: 47 })),
        (47, Block::PinName(PinName { next: 0, name: 10, number: 46 })),
        (32, Block::Track(Track { next: 34, on: COPPER, first: 33, fields: 0 })),
        (33, line(32, [5_000, 2_200], [9_000, 2_200])),
        (34, Block::Via(Via { next: 30, at: [9_000, 2_200], stack: 51, fields: 0, placed: 0 })),
        (50, smd()),
        (51, stack(9, 300, &[round, round], &[])),
        (60, Block::Footprint(Footprint { next: 0, name: 5, first: 61, fields: 0 })),
        (61, Block::Placed(placed)),
        (62, Block::Graphic(Graphic { next: 61, on: SILK, first: 63, fields: 0 })),
        (63, line(62, [4_000, 2_500], [4_000, 3_500])),
        (64, text(61, SILK_NAME, 65, [7_000, 3_000])),
        (65, Block::Letters("R1".to_owned())),
        (70, Block::Component(resistor)),
        (71, Block::Instance(instance)),
        (72, field(70, super::code::VALUE, Value::Text("10k".to_owned()))),
        (80, Block::Rect(outline)),
        (81, Block::LayerNames(names.to_vec())),
        (82, sizes()),
    ];
    let mut file = File::made(Role::Board, NAMES, blocks);
    file.head.nets = Chain { first: 20, end: 0 };
    file.head.footprints = Chain { first: 60, end: 0 };
    file.head.shapes = Chain { first: 80, end: 0 };
    file.head.layers[usize::from(class::COPPER)] = 81;
    file
}

fn value<'a>(fields: &'a [Field], name: &str) -> &'a str {
    fields.iter().find(|f| f.name == name).map_or("", |f| f.text.text.as_str())
}

#[test]
fn a_board() {
    let b = convert(&board(false)).board;
    assert_eq!(b.nets, ["", "GND", "+5V"]);
    let [f] = &b.footprints[..] else { panic!("one part") };
    assert_eq!((f.reference(), f.name.as_str(), f.position), ("R1", "R0603", um(5_000, -3_000)));
    assert_eq!((value(&f.fields, "Value"), value(&f.fields, "Device Type")), ("10k", "RES"));
    assert_eq!((f.angle.0, f.back, f.mounting), (90.0, false, Mounting::Smd));
    let [one, two] = &f.pads[..] else { panic!("two pads") };
    assert_eq!((one.number.as_str(), one.pin_name.as_str(), one.net), ("1", "ANODE", 1));
    assert_eq!((two.number.as_str(), two.pin_name.as_str(), two.net), ("2", "", 2));
    assert_eq!((one.kind, one.position), (PadKind::Smd, um(-800, 0)));
    assert_eq!((one.mask_margin, one.paste_margin), (Some(50_000), Some(0)));
    // The first pad is at the end of the track.
    assert_eq!(f.global(one.position), um(5_000, -2_200));
    let [t] = &b.tracks[..] else { panic!("one track") };
    assert_eq!((t.start, t.end), (um(5_000, -2_200), um(9_000, -2_200)));
    assert_eq!((t.net, t.width, t.layer), (1, 200_000, Layer::F_CU));
    let [v] = &b.vias[..] else { panic!("one via") };
    assert_eq!((v.position, v.net, v.size, v.hole), (t.end, 1, 600_000, 300_000));
    assert_eq!((v.top, v.bottom), (Layer::F_CU, Layer::B_CU));
    // What is drawn in a part turns with it.
    let [d] = &f.drawings[..] else { panic!("one line") };
    let Geometry::Line(from, to) = d.geometry else { panic!("a line") };
    assert_eq!((from, to), (um(-500, -1_000), um(500, -1_000)));
    assert_eq!(d.layers, LayerSet::of(&[Layer::F_SILK]));
    let name = &f.fields[0].text;
    assert!(name.visible);
    assert_eq!((name.layer, name.size), (Layer::F_SILK, um(800, 1_000)));
    let edge = b.drawings.iter().filter(|d| d.layers.contains(Layer::EDGE)).count();
    assert_eq!((edge, b.drawings.len()), (1, 1));
}

#[test]
fn a_part_on_the_back() {
    let b = convert(&board(true)).board;
    let f = &b.footprints[0];
    assert!(f.back);
    assert!(
        f.pads.iter().all(|p| p.layers.contains(Layer::B_CU) && !p.layers.contains(Layer::F_CU))
    );
    // It is turned over from left to right first, and by a quarter of a turn then.
    assert_eq!(f.global(f.pads[0].position), um(5_000, -3_800));
}

#[test]
fn what_was_read_twice_is_the_same() {
    let all = || {
        let c = convert(&board(false));
        format!("{:?} {}", c.board, c.report)
    };
    assert_eq!(all(), all());
}

#[test]
fn a_footprint_in_a_file() {
    let pin = |text, x| Block::Pin(Pin { at: [x, 0], stack: 50, text, angle: 0 });
    let number = On { class: class::PACKAGE, sub: 0xf9 };
    let line = Line { next: 62, width: 150, start: [-1_500, 700], end: [1_500, 700] };
    let format = On { class: class::DRAWING_FORMAT, sub: 0xfd };
    let names = ["TOP", "BOTTOM"].map(|n| LayerName { name: n.to_owned(), flags: 0 });
    let mechanical = match stack(9, 1_000, &[shape(2, 200, 200); 2], &[]) {
        Block::Stack(s) => Block::Stack(Box::new(Stack { plated: false, ..*s })),
        other => other,
    };
    let blocks = vec![
        (40, pin(41, -800)),
        (41, text(40, number, 42, [-800, 0])),
        (42, Block::Letters("A".to_owned())),
        (43, pin(44, 800)),
        (44, text(43, number, 45, [800, 0])),
        (45, Block::Letters("K".to_owned())),
        (46, Block::Pin(Pin { at: [0, 3_000], stack: 51, text: 0, angle: 0 })),
        (50, smd()),
        (51, mechanical),
        (62, Block::Graphic(Graphic { next: 66, on: SILK, first: 63, fields: 0 })),
        (63, Block::Line(line)),
        (64, text(0, SILK_NAME, 65, [0, 1_500])),
        (65, Block::Letters("REF".to_owned())),
        (66, Block::Graphic(Graphic { next: 0, on: format, first: 67, fields: 0 })),
        (67, Block::Line(Line { next: 66, width: 0, start: [0, 0], end: [90_000, 0] })),
        (81, Block::LayerNames(names.to_vec())),
        (82, sizes()),
    ];
    let mut file = File::made(Role::Footprint, NAMES, blocks);
    file.head.graphics = Chain { first: 62, end: 0 };
    file.head.texts = Chain { first: 64, end: 0 };
    file.head.layers[usize::from(class::COPPER)] = 81;
    let b = footprint(&file, "D0603").board;
    let [f] = &b.footprints[..] else { panic!("one footprint") };
    assert_eq!(
        (f.name.as_str(), f.reference(), value(&f.fields, "Value")),
        ("D0603", "REF**", "D0603")
    );
    assert!(f.fields[0].text.visible);
    let numbers: Vec<&str> = f.pads.iter().map(|p| p.number.as_str()).collect();
    assert_eq!(numbers, ["A", "K", ""]);
    // Copper that the drill takes away is not there.
    let hole = &f.pads[2];
    let hole_copper = hole.copper.front();
    assert_eq!((hole.kind, hole_copper.size), (PadKind::Mechanical, um(1_000, 1_000)));
    assert_eq!(hole_copper.shape, PadShape::Circle);
    // The frame around the drawing and the numbers of the pins are not drawn.
    assert_eq!((f.drawings.len(), f.texts.len()), (1, 0));
}
