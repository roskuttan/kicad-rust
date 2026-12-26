//! From a small schematic to files for the factory.

use ecad_board::{BLANK, Board};
use ecad_compute::{Choice, Compute, Watch};
use ecad_arrange::Form;
use ecad_finish::{About, Aim, Allowed, Ask, Built, build, files, layouts};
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
fn a_schematic_gives_several_boards_to_choose_from() {
    let folder = Folder::new("layouts");
    let parts: String = (0..12)
        .map(|i| {
            let label = |net: String, at: f64, id: u32| {
                format!(r#"(label "{net}" (at {at} 50 0) (uuid "00000000-0000-0000-0000-{id:012}"))"#)
            };
            let x = 50 + 20 * i;
            let ends = [
                label(format!("N{i}"), f64::from(x) - 5.08, 200 + 2 * i),
                label(format!("N{}", (i + 1) % 12), f64::from(x) + 5.08, 201 + 2 * i),
            ];
            symbol(&format!("R{}", i + 1), i + 1, x, "Parts:Small") + &ends.concat()
        })
        .collect();
    let path = folder.0.join("p.kicad_sch");
    fs::write(&path, schematic(&parts).replace(WIRES, "")).unwrap();
    let libraries = Libraries::with(&Places {
        project: folder.0.clone(),
        settings: folder.0.join("none"),
        installed: folder.0.join("none"),
        ..Places::default()
    });
    let design = Design::load(&path).unwrap();
    let to = folder.0.join("boards");
    let mut seen = Vec::new();
    let all = layouts(
        &design,
        &path,
        &to,
        &libraries,
        Ask { form: Form::Round, allowed: Allowed { both_sides: true, ..Allowed::NONE }, ..Ask::default() },
        &Compute::new(Choice::default()),
        &Watch::default(),
        &mut |l| seen.push(l.name.clone()),
    )
    .unwrap();
    let names: Vec<&str> = all.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, seen);
    assert_eq!(names[0], "usual");
    assert!(all[0].aims.contains(&Aim::Usual) && all[0].aims.contains(&Aim::Cheapest));
    let last = all.last().unwrap();
    assert!(last.aims.contains(&Aim::Smallest) && last.facts.area < all[0].facts.area);
    assert!(last.facts.on_back > 0 && !last.why.is_empty() && !last.extras.is_empty());
    for l in &all {
        assert_eq!(l.facts.open, 0, "{}", l.name);
        let board = Board::open(&to.join(&l.name).join("p.kicad_pcb")).unwrap();
        assert_eq!(board.footprints.len(), 12);
    }
    // Beginning with one of them, only smaller ones are made, and the page stays as it is.
    let file = path.with_extension("kicad_pcb");
    let text = fs::read_to_string(to.join("usual/p.kicad_pcb")).unwrap();
    fs::write(&file, text.replace("\"A4\"", "\"A3\"")).unwrap();
    let begin = Board::open(&file).unwrap();
    let again = folder.0.join("again");
    let ask = Ask { allowed: Allowed::NONE, begin: Some(&begin), only_smaller: true, ..Ask::default() };
    let (compute, watch) = (Compute::new(Choice::default()), Watch::default());
    let smaller = layouts(&design, &path, &again, &libraries, ask, &compute, &watch, &mut |_| ()).unwrap();
    assert_eq!(smaller[0].facts, all[0].facts);
    assert!(smaller.len() == 2 && smaller[1].uses == Allowed::NONE);
    assert!(smaller[1].built.board.doc.write(Default::default()).contains("\"A3\""));
    assert_eq!(fs::read_dir(&again).unwrap().count(), 1);
    // Nothing is left of tries that were not worth it.
    assert_eq!(fs::read_dir(&to).unwrap().count(), all.len());
}

/// Ground beside the mains comes before all other doubts.
#[test]
fn no_files_without_a_word_about_the_mains() {
    let pad = |number: &str, net: &str, x: i32| {
        format!(r#"(pad "{number}" smd rect (at {x} 0) (size 1 1) (layers "F.Cu") (net "{net}") (pinfunction "{number}") (pintype "passive"))"#)
    };
    let part = |lib: &str, name: &str, y: i32, pads: String| {
        format!(
            r#"(footprint "{lib}" (layer "F.Cu") (at 0 {y}) (property "Reference" "{name}" (at 0 0) (layer "F.SilkS"))
            (property "Value" "{name}" (at 0 0) (layer "F.Fab")) {pads})"#
        )
    };
    let text = format!(
        r#"(kicad_pcb (version 20260206) (generator "test") (layers (0 "F.Cu" signal) (2 "B.Cu" signal)) {}{})"#,
        part("TerminalBlock:TerminalBlock_1x02", "J1", 0, pad("1", "/AC_L", 0) + &pad("2", "/AC_N", 8)),
        part("Connector:PinHeader_1x02", "J2", 3, pad("1", "+5V", 0) + &pad("2", "GND", 8)),
    );
    let doubts = ecad_finish::doubts(&Board::parse(text).unwrap(), false);
    assert_eq!(doubts[0].about, About::Isolation);
    assert!(doubts[0].text.contains("(mains)"), "{}", doubts[0].text);
}

/// A new board keeps what carries the mains 5 mm away from all else by itself, and says so in its rules.
#[test]
fn a_new_board_keeps_the_mains_apart() {
    let folder = Folder::new("mains");
    let symbols = symbol("R1", 1, 50, "Parts:Small") + &symbol("R2", 2, 100, "Parts:Small");
    let page = schematic(&symbols).replacen("\"A\" (at 44.92", "\"AC_L\" (at 44.92", 1).replacen("\"B\" (at 55.08", "\"AC_N\" (at 55.08", 1);
    let built = folder.build_page(&page, Board::parse(BLANK).unwrap());
    let pads = |name: &str| {
        let f = built.board.footprints.iter().find(|f| f.reference() == name).unwrap();
        f.pads.iter().map(|p| p.position).collect::<Vec<_>>()
    };
    let (mains, others) = (pads("R1"), pads("R2"));
    let least = mains.iter().flat_map(|a| others.iter().map(|b| a.distance(*b))).fold(f64::MAX, f64::min);
    // Each pad reaches half a millimetre from its middle.
    assert!(least >= 6e6, "{least}");
    assert!(built.doubts.iter().all(|d| d.about != About::Isolation), "{:?}", built.doubts);
    assert!(built.board.beside.rules.as_ref().is_some_and(|r| r.contains("isolation mains to others")));
}
