//! Draws small schematics.

use ecad_scene::{Ink, Scene, Surface, build_page};
use ecad_schematic::{Classes, Design, Nets};
use std::path::PathBuf;

/// Writes a project to a folder of its own and draws its first page.
fn draw(name: &str, page: &str, project: &str) -> Scene {
    let folder: PathBuf =
        std::env::temp_dir().join(format!("ecad-page-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("test.kicad_sch");
    std::fs::write(&file, page).unwrap();
    std::fs::write(folder.join("test.kicad_pro"), project).unwrap();
    let design = Design::load(&file).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    build_page(&design, &Classes::new(&design, &Nets::new(&design)), 0)
}

fn page(items: &str) -> String {
    format!("(kicad_sch (version 20261130) (uuid \"a\") (paper \"A4\") (lib_symbols) {items})")
}

/// Widths of all lines of an ink.
fn widths(scene: &Scene, ink: Ink) -> Vec<f32> {
    let sheets =
        scene.sheets.iter().filter(|s| matches!(s.surface, Surface::Ink(i, _) if i == ink));
    sheets.flat_map(|s| s.bars.iter().map(|b| b.across * 2.0)).collect()
}

#[test]
fn dashes_end_on_every_line() {
    // Rounding once kept the last dash of this outline from ever ending.
    let points = "(xy 223.52 20.32) (xy 223.52 74.93) (xy 113.03 74.93) (xy 113.03 20.32)";
    let area = format!(
        "(rule_area (polyline (pts {points}) (stroke (width 0) (type dash)) (fill (type none))))"
    );
    let scene = draw("dashes", &page(&area), "{}");
    let dashes = widths(&scene, Ink::RuleArea).len();
    // 330.2 mm, with a dash every 15 line widths.
    assert!((140..=155).contains(&dashes), "{dashes}");
}

#[test]
fn flags_and_patterns_give_wires_their_class() {
    let project = r#"{"net_settings": {
        "meta": {"version": 4},
        "classes": [
            {"name": "Default", "wire_width": 6},
            {"name": "Power", "wire_width": 20, "priority": 0},
            {"name": "Clock", "wire_width": 10, "priority": 1}
        ],
        "netclass_patterns": [{"netclass": "Clock", "pattern": "*CLK*"}]
    }}"#;
    let wire =
        |y: i32| format!("(wire (pts (xy 20 {y}) (xy 40 {y})) (stroke (width 0) (type default)))");
    let font = "(effects (font (size 1.27 1.27)))";
    let flag = format!(
        "(netclass_flag \"\" (length 2.54) (shape round) (at 30 20 0) {font}
            (property \"Netclass\" \"Power\" (at 30 15 0) {font}))"
    );
    // As in KiCad, a flag does nothing on a wire without a name.
    let label = |name: &str, y: i32| format!("(label \"{name}\" (at 20 {y} 0) {font})");
    let all = [wire(20), wire(30), wire(40), flag, label("VCC", 20), label("CLK1", 30)].concat();
    let mut found = widths(&draw("classes", &page(&all), project), Ink::Wire);
    found.sort_by(f32::total_cmp);
    assert_eq!(found, [6.0, 10.0, 20.0].map(|mils| mils * 25_400.0));
}

#[test]
fn an_empty_board_can_be_drawn() {
    let text = "(kicad_pcb (version 20240108) (layers (0 \"F.Cu\" signal) (31 \"B.Cu\" signal)))";
    let board = ecad_board::Board::parse(text).unwrap();
    assert!(ecad_scene::build(&board).bounds.is_empty());
}

#[test]
fn pages_have_a_frame() {
    let scene = draw("frame", &page(""), "{}");
    let (w, h) = scene.bounds.size();
    // A4, less a margin of 10 mm. Lines are 0.15 mm wide.
    assert!((w - 277_150_000).abs() < 100 && (h - 190_150_000).abs() < 100, "{w} {h}");
    let empty = r#"{"schematic": {"page_layout_descr_file": "empty.kicad_wks"}}"#;
    assert!(draw("bare", &page(""), empty).bounds.is_empty());
}

#[test]
fn pictures_have_their_place() {
    let dot = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==";
    let text = format!(
        "(kicad_pcb (version 20260710) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal))
         (image (at 10 20) (layer \"F.Cu\") (rotate 90) (scale 300) (data \"{dot}\")))"
    );
    let scene = ecad_scene::build(&ecad_board::Board::parse(&text).unwrap());
    let [tile] = &scene.tiles[..] else { panic!("{:?}", scene.tiles) };
    // One pixel at 300 per inch, 300 times as large. Its right edge now points up.
    assert_eq!((tile.center, tile.down[1].round()), ([10_000_000, 20_000_000], 0.0));
    assert_eq!(tile.across[1].round(), -12_700_000.0);
    assert_eq!(scene.bounds.size(), (25_400_000, 25_400_000));
}

#[test]
fn close_mask_openings_are_joined() {
    let pad = |x: f64| format!("(pad \"1\" smd rect (at {x} 0) (size 1 1) (layers \"F.Cu\" \"F.Mask\"))");
    let shapes = |web: f64| {
        let text = format!(
            "(kicad_pcb (version 20240108)
             (layers (0 \"F.Cu\" signal) (31 \"B.Cu\" signal) (39 \"F.Mask\" user))
             (setup (pad_to_mask_clearance 0) (solder_mask_min_width {web}))
             (footprint \"x\" (layer \"F.Cu\") (at 10 10) {}))",
            [0.0, 1.2, 2.6].map(pad).concat()
        );
        let board = ecad_board::Board::parse(&text).unwrap();
        let scene = ecad_scene::build(&board);
        let mask = scene.sheet(Surface::Layer(ecad_board::Layer::F_MASK)).unwrap().clone();
        (mask.bars.len(), mask.vertices)
    };
    assert_eq!(shapes(0.2), (3, vec![]));
    // The first two are 0.2 mm apart, the others 0.4.
    let (bars, bridge) = shapes(0.25);
    let x = bridge.iter().map(|v| v.at[0]);
    assert_eq!((bars, x.clone().min(), x.max()), (3, Some(9_500_000), Some(11_700_000)));
    assert!(shapes(0.45).1.iter().any(|v| v.at[0] == 13_100_000));
}

/// Older files leave out the dot, and there is no wire that it could belong to.
#[test]
fn pins_that_meet_without_a_wire_get_a_dot() {
    let library = "(lib_symbols (symbol \"L:P\" (symbol \"P_1_1\" (pin passive line (at 0 0 0) \
                   (length 2.54) (name \"A\") (number \"1\")))))";
    let part = |i: u32| format!("(symbol (lib_id \"L:P\") (at 50.8 50.8 {}) (uuid \"{i}\"))", i * 90);
    let parts = [0, 1, 2].map(part).concat();
    let page = format!("(kicad_sch (version 20230121) (uuid \"a\") (paper \"A4\") {library} {parts})");
    let scene = draw("meeting", &page, "{}");
    let dots = |s: &&ecad_scene::Sheet| matches!(s.surface, Surface::Ink(Ink::Junction, _));
    assert_eq!(scene.sheets.iter().filter(dots).count(), 1);
}
