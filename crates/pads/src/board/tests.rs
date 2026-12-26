use crate::design::Design;
use ecad_import::board::*;
use ecad_import::{Level, Report};

/// Two diodes with lettered pins, one on the back, a via, a piece of copper and a poured area.
const BOARD: &str = "\
!PADS-POWERPCB-V9.5-METRIC! DESIGN DATABASE ASCII FILE 1.0

*PCB*        GENERAL PARAMETERS OF THE PCB DESIGN

UNITS        1
MAXIMUMLAYER 4

*LINES*      LINES ITEMS

EDGE            BOARD    0 0 1 0
CLOSED 5 0.1 0 0
0 0
40 0
40 30
0 30
0 0

SHAPE           COPPER   20 5 1 0 GND
COPCLS 5 0.5 0 1
0 0
4 0
4 2
0 2
0 0

*VIA*  ITEMS

STDVIA 0.3 4
-2 0.6 R
-1 0.6 R
0 0.6 R
25 1.2 R

*PARTDECAL*  ITEMS

DIODE            M 0 0  1  2 2 0 1
OPEN 2 0.2 0 26
-1 1
1 1
VALUE -1 1.5 0 26 1 0.15 N LEFT DOWN
Regular <Romansim Stroke Font>
Ref.Des.
T-2 0 -2 0 1
T2 0 2 0 2
PAD 0 3
-2 1.2 R 0.8
-1 1.2 R
0 1.2 R
PAD 1 3
-2 1.2 S 0.8
-1 1 R
0 1.2 S

*PARTTYPE*   ITEMS

DIODE DIODE DIO  1   0   2     0 Y
G 0 2
K.0.U.CATHODE A.0.U.
K A

*PART*       ITEMS

D1 DIODE 10 10 90 U N 0 -1 0 -1 0
D2 DIODE 30 10 90 U M 0 -1 0 -1 0

*ROUTE*      ITEMS

*SIGNAL* GND 0 0
D1.K D2.K
10 8 1 0.2 1280 TEARDROP N 90 90
20 8 1 0.2 1536 STDVIA TEARDROP P 90 90 N 90 90
30 8 65 0.2 768 TEARDROP P 90 90

*SIGNAL* ~RESET 0 0
D1.A D9.7
10 12 0 0.2 1280
20 20 65 0.2 768

*MISC*      MISCELLANEOUS PARAMETERS

LAYER DATA
{
LAYER 1
{
LAYER_NAME Top
LAYER_TYPE ROUTING
COMPONENT Y
ASSOCIATED_SILK_SCREEN Silk Top
}
LAYER 2
{
LAYER_NAME Inner 2
LAYER_TYPE ROUTING
}
LAYER 3
{
LAYER_NAME Inner 3
LAYER_TYPE ROUTING
}
LAYER 4
{
LAYER_NAME Bottom
LAYER_TYPE ROUTING
COMPONENT Y
ASSOCIATED_SILK_SCREEN Silk Bottom
}
LAYER 26
{
LAYER_NAME Silk Top
LAYER_TYPE SILK_SCREEN
}
LAYER 29
{
LAYER_NAME Silk Bottom
LAYER_TYPE SILK_SCREEN
}
}

*END*
";

fn read(text: &str) -> (Design, Board, Report) {
    let design = crate::text::read(text.as_bytes()).expect("it is a board");
    let out = super::convert(&design);
    (design, out.board, out.report)
}

fn round(p: ecad_geom::Pt) -> (f64, f64) {
    let mm = |v: i32| (f64::from(v) / 10_000.0).round() / 100.0;
    (mm(p.x), mm(p.y))
}

#[test]
fn nothing_is_skipped() {
    let (design, board, _) = read(BOARD);
    assert_eq!(design.skipped, Default::default());
    assert_eq!((board.footprints.len(), board.vias.len()), (2, 1));
    assert_eq!(board.tracks.len(), 2);
}

#[test]
fn pins_have_the_names_that_the_part_type_gives_them() {
    let (_, board, report) = read(BOARD);
    let pads = &board.footprints[0].pads;
    let named: Vec<_> =
        pads.iter().map(|p| (p.number.as_str(), board.nets[p.net].as_str())).collect();
    assert_eq!(named, [("K", "GND"), ("A", "~{RESET}")]);
    assert_eq!(pads[0].pin_name, "CATHODE");
    let lost: Vec<_> = report.notes.iter().filter(|n| n.level == Level::Lost).collect();
    assert!(lost.iter().any(|n| format!("{n:?}").contains("D9.7")), "{lost:?}");
}

#[test]
fn joined_pins_keep_their_numbers() {
    // Pulsonix writes the pins that the footprint joins as one word.
    let (_, board, _) = read(&BOARD.replace("K A\n", "1,2 1,2\n").replace("D1.K", "D1.1"));
    let pads = &board.footprints[0].pads;
    assert_eq!((pads[0].number.as_str(), board.nets[pads[0].net].as_str()), ("1", "GND"));
}

#[test]
fn the_second_row_of_a_padstack_is_for_the_layers_inside() {
    let (_, board, _) = read(BOARD);
    let Stack::FrontInnerBack { front, inner, back } = &board.footprints[0].pads[0].copper else {
        panic!("the pad differs between layers");
    };
    assert_eq!((&front.shape, &back.shape), (&PadShape::Rect, &PadShape::Rect));
    assert_eq!(inner.shape, PadShape::Circle);
}

#[test]
fn parts_on_the_back_are_turned_and_then_mirrored() {
    let (_, board, _) = read(BOARD);
    let place = |i: usize, pad: usize| {
        let f = &board.footprints[i];
        round(f.global(f.pads[pad].position))
    };
    // Y goes down here. The first pin is below the middle on the front, turned by 90 degrees.
    assert_eq!((place(0, 0), place(0, 1)), ((10.0, -8.0), (10.0, -12.0)));
    assert_eq!((place(1, 0), place(1, 1)), ((30.0, -8.0), (30.0, -12.0)));
    assert!(board.footprints[1].back);
    let label = &board.footprints[1].fields.iter().find(|f| f.name == "Reference").unwrap().text;
    assert_eq!((label.layer, label.mirror), (Layer::B_SILK, true));
}

#[test]
fn labels_that_are_down_stand_on_their_point() {
    let (_, board, _) = read(BOARD);
    let label = &board.footprints[0].fields.iter().find(|f| f.name == "Reference").unwrap().text;
    assert_eq!((label.h_align, label.v_align), (ecad_board::HAlign::Left, ecad_board::VAlign::Bottom));
}

#[test]
fn copper_ends_at_its_outline() {
    let (_, board, _) = read(BOARD);
    let shape = board.drawings.iter().find(|d| d.layers.contains(Layer::F_CU)).expect("the copper");
    assert_eq!((shape.width, shape.fill), (0, ecad_board::Fill::Solid));
    assert_eq!(board.nets[shape.net], "GND");
}

#[test]
fn teardrops_at_vias_go_by_the_copper_of_the_via() {
    let (_, board, _) = read(BOARD);
    // The row for planes is twice as wide.
    let drops: Vec<_> = board.zones.iter().filter(|z| z.keepout.is_none()).collect();
    assert_eq!(drops.len(), 4);
    let wide = |z: &Zone| {
        let points = z.outline[0].points();
        let (low, high) = (points.iter().map(|p| p.y).min(), points.iter().map(|p| p.y).max());
        high.unwrap() - low.unwrap()
    };
    let mut wides: Vec<i32> = drops.iter().map(|z| wide(z)).collect();
    wides.sort_unstable();
    assert_eq!(wides, [540_000, 540_000, 1_080_000, 1_080_000]);
}

#[test]
fn other_texts_are_not_boards() {
    for text in ["", "*PADS-LIBRARY-PCB-DECALS-V9*\n", "(kicad_pcb (version 20241229))"] {
        assert!(crate::text::read(text.as_bytes()).is_none(), "{text}");
    }
}
