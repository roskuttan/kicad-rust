//! From a small schematic to files for the factory.

use ecad_board::{BLANK, Board};
use ecad_compute::{Choice, Compute, Watch};
use ecad_finish::{About, Built, build, files};
use ecad_library::{Libraries, Places};
use ecad_schematic::Design;
use std::fs;
use std::path::PathBuf;

const TABLE: &str = r#"(fp_lib_table (version 7)
  (lib (name "Parts")(type "KiCad")(uri "${KIPRJMOD}/parts.pretty")(options "")(descr "")))"#;
const FOOTPRINT: &str = r#"(footprint "Small" (version 20241229) (generator "test") (layer "F.Cu")
  (property "Reference" "REF**" (at 0 -2 0) (layer "F.SilkS") (effects (font (size 1 1) (thickness 0.15))))
  (property "Value" "Small" (at 0 2 0) (layer "F.Fab") (effects (font (size 1 1) (thickness 0.15))))
  (attr smd)
  (fp_rect (start -2 -1) (end 2 1) (stroke (width 0.05) (type solid)) (fill none) (layer "F.CrtYd"))
  (pad "1" smd rect (at -1 0) (size 1 1) (layers "F.Cu" "F.Mask" "F.Paste"))
  (pad "2" smd rect (at 1 0) (size 1 1) (layers "F.Cu" "F.Mask" "F.Paste")))"#;
/// Joins the two pins of each part with those of the next.
const WIRES: &str = r#"
  (label "A" (at 44.92 50 0) (uuid "00000000-0000-0000-0000-000000000091"))
  (label "B" (at 55.08 50 0) (uuid "00000000-0000-0000-0000-000000000092"))
  (label "A" (at 94.92 50 0) (uuid "00000000-0000-0000-0000-000000000093"))
  (label "B" (at 105.08 50 0) (uuid "00000000-0000-0000-0000-000000000094"))"#;

fn symbol(reference: &str, id: u32, x: u32, footprint: &str) -> String {
    format!(
        r#"(symbol (lib_id "T:R") (at {x} 50 0) (unit 1) (exclude_from_sim no) (in_bom yes) (on_board yes) (dnp no)
    (uuid "00000000-0000-0000-0000-{id:012}")
    (property "Reference" "{reference}" (at {x} 48 0))
    (property "Value" "1k" (at {x} 52 0))
    (property "Footprint" "{footprint}" (at {x} 50 0))
    (instances (project "p" (path "/11111111-1111-1111-1111-111111111111" (reference "{reference}") (unit 1)))))"#
    )
}

fn schematic(symbols: &str) -> String {
    format!(
        r#"(kicad_sch (version 20250114) (generator "test") (uuid "11111111-1111-1111-1111-111111111111") (paper "A4")
  (lib_symbols (symbol "T:R" (exclude_from_sim no) (in_bom yes) (on_board yes)
    (property "Reference" "R" (at 0 0 0)) (property "Value" "R" (at 0 0 0))
    (symbol "R_1_1"
      (pin passive line (at -5.08 0 0) (length 2.54) (name "A") (number "1"))
      (pin passive line (at 5.08 0 180) (length 2.54) (name "B") (number "2")))))
  {WIRES} {symbols}
  (sheet_instances (path "/" (page "1"))))"#
    )
}

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let folder =
            std::env::temp_dir().join(format!("ecad-finish-{name}-{}", std::process::id()));
        fs::create_dir_all(folder.join("parts.pretty")).unwrap();
        fs::write(folder.join("fp-lib-table"), TABLE).unwrap();
        fs::write(folder.join("parts.pretty/Small.kicad_mod"), FOOTPRINT).unwrap();
        Folder(folder)
    }

    fn build(&self, symbols: &str, board: Board) -> Built {
        self.build_page(&schematic(symbols), board)
    }

    fn build_page(&self, page: &str, board: Board) -> Built {
        let path = self.0.join("p.kicad_sch");
        fs::write(&path, page).unwrap();
        let libraries = Libraries::with(&Places {
            project: self.0.clone(),
            settings: self.0.join("none"),
            installed: self.0.join("none"),
            ..Places::default()
        });
        let design = Design::load(&path).unwrap();
        let compute = Compute::new(Choice::default());
        build(&design, board, &libraries, &compute, &Watch::default()).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_schematic_becomes_files() {
    let folder = Folder::new("files");
    let two = symbol("R1", 1, 50, "Parts:Small") + &symbol("R2", 2, 100, "Parts:Small");
    let made = folder.build(&two, Board::parse(BLANK).unwrap());
    assert_eq!(made.doubts, []);
    assert_eq!(made.board.footprints.len(), 2);
    assert!(!made.board.tracks.is_empty());
    // It has no holes, so there is no map of them.
    let names: Vec<String> = files(&made.board, "p").into_iter().map(|f| f.name).collect();
    assert_eq!(names, ["p-gerber.zip", "p.d356", "p-all-pos.csv", "p-parts.csv"]);

    assert!(made.board.zones.is_empty());

    // Another part comes later. What was there stays.
    let places =
        |b: &Board| b.footprints.iter().take(2).map(|f| f.transform.translate).collect::<Vec<_>>();
    let before = places(&made.board);
    let three = two + &symbol("R3", 3, 150, "Parts:Gone");
    let more = folder.build(&three, made.board);
    assert_eq!(places(&more.board), before);
    let [doubt] = &more.doubts[..] else { panic!("{:?}", more.doubts) };
    assert_eq!(doubt.about, About::Schematic);
    assert_eq!(doubt.text, "1 part of the schematic is not on the board: R3");
}

#[test]
fn a_board_with_a_ground_gets_it_on_both_sides() {
    let folder = Folder::new("ground");
    let three = [("R1", 50), ("R2", 100), ("R3", 150)];
    let parts: String =
        (1..).zip(three).map(|(i, (r, x))| symbol(r, i, x, "Parts:Small")).collect();
    let more = r#"(label "A" (at 144.92 50 0) (uuid "00000000-0000-0000-0000-000000000095"))
        (label "B" (at 155.08 50 0) (uuid "00000000-0000-0000-0000-000000000096"))"#;
    let page = schematic(&(more.to_owned() + &parts)).replace(r#""B""#, r#""GND""#);
    let made = folder.build_page(&page, Board::parse(BLANK).unwrap());
    assert_eq!(made.doubts, []);
    let sides: Vec<String> =
        made.board.zones.iter().map(|z| z.layers.iter().map(|l| l.name()).collect()).collect();
    assert_eq!(sides, ["F.Cu", "B.Cu"]);
    for z in &made.board.zones {
        assert_eq!(made.board.nets[z.net.0 as usize].trim_start_matches('/'), "GND");
        assert!(!z.fills.is_empty());
    }
}

#[test]
fn a_pad_that_hangs_on_one_bridge_is_joined_better() {
    let track = |n: u32, a: &str, b: &str| {
        format!(r#"(segment (start {a}) (end {b}) (width 0.2) (layer "F.Cu") (net "S") (uuid "00000000-0000-0000-0000-{n:012}"))"#)
    };
    let area = |layer: &str| {
        format!(
            r#"(zone (net "GND") (layer "{layer}") (hatch edge 0.5) (connect_pads (clearance 0.2)) (min_thickness 0.25)
            (fill yes (thermal_gap 0.3) (thermal_bridge_width 0.3)) (polygon (pts (xy 0 0) (xy 20 0) (xy 20 20) (xy 0 20))))"#
        )
    };
    let pad = |name: &str, x: i32| {
        format!(
            r#"(footprint "T:{name}" (layer "F.Cu") (at {x} 10) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
            (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net "GND")))"#
        )
    };
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "x") (general (thickness 1.6))
        (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
        (gr_rect (start 0 0) (end 20 20) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))
        {} {} {} {} {} {} {})"#,
        pad("A", 5),
        pad("B", 15),
        track(1, "4.2 9", "4.2 11"),
        track(2, "4.2 11", "5.8 11"),
        track(3, "5.8 11", "5.8 9"),
        area("F.Cu"),
        area("B.Cu"),
    );
    let mut board = Board::parse(&text).unwrap();
    let poured = ecad_fill::refill(board.clone());
    board.edit("Fill zones", |e| poured.store(e)).unwrap();
    let weak = |b: &Board| {
        let all = ecad_drc::check(b.clone(), false).findings;
        all.iter().filter(|f| f.kind == ecad_drc::Kind::StarvedThermal).count()
    };
    assert_eq!(weak(&board), 1);
    let better = ecad_finish::mend(&board).unwrap().expect("there is room above it");
    assert_eq!(weak(&better), 0);
    assert_eq!((better.tracks.len(), better.vias.len()), (4, 1));
}
